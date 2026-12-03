#!/usr/bin/env python3
"""Which components a retry of the server install proof rebuilds, and what it cannot take.

    server-plan-retry.py select --base COMMIT [--root DIR]

A retry (tools/ci/server-plan-retry.sh) installs the Tilo Server from a base an earlier
dispatch built: the installer medium and its bundle, the test Imager and the owner's dev
disk, all of COMMIT. The tree under test differs from COMMIT; this decides how each
difference reaches the proof, and prints it as one JSON document:

  components  rebuilt as tilo-vm layers (os/components.toml) from this tree
  server      of those, the server image's (`images = ["host"]`): the live installer copies
              their layers into the installed server's tilo-vm state, and its first boot merges them
  medium      of those, the ones the live medium itself runs: the Imager stages their layers
              for the medium, which applies them to its own root before the installer starts
  owner       of those, the OS image's, which the owner's dev disk takes before its session starts
  direct      files the proof reads straight from this tree (its scripts)
  outside     files no part of this proof builds or reads
  refused     differences the base would have to be rebuilt for, each with the reason
  notes       what this retry does not reach though it carries on, each with the reason

A difference is refused when it would change what the base holds and a layer cannot
replace: a boot component (the kernel, the UKI, the bootloader, the installer medium's own
UI: each takes effect only on a cold boot of a sealed image), a program of the encrypted
root's early boot (the initramfs), the layer mechanism itself, or any other part of an OS
image (os/: units, image files, Containerfiles). A session component is refused too: it
merges through a machine's own session, and the owner's session here is one the proof's
driver starts, not a tilo-vm account.

A medium component is accepted because a development medium applies the layers it is staged
with to its own root (os/dev/tilo-medium-layers.service): only a medium that trusts
development signatures is built with that unit, and only its userspace programs reach it.
`tilo-auth` is one copy of the userspace component and one of the initramfs: the medium and
the installed system take the userspace copy, the initramfs keeps the base's, and that gap
is reported as a note rather than refused.

A change is attributed per program, not per package: a file that is one program's own
source (its `[[bin]]` path, or the directory a `main.rs` bin owns) reaches only that
program; any other file of a package reaches every program it and its dependants build.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
import subprocess
import sys
import tomllib

TOOLS = Path(__file__).resolve().parents[1]
if str(TOOLS) not in sys.path:
    sys.path.append(str(TOOLS))
from ci.workspace_graph import cargo_metadata, file_at, lockfile_change, owner_for, package_maps

# What this proof runs from the tree itself, so a change to it needs no rebuild.
DIRECT = (
    "os/dev/test-server-plan-install-cycle.sh",
    "os/dev/prepare-server-plan-retained.sh",
    "os/dev/server-plan-owner.sh",
    "os/dev/vm.sh",
    "tools/ci/server-plan-retry.sh",
    "tools/ci/server-plan-retry.py",
    "tools/ci/server-plan-base.env",
    "tools/ci/install-packages.sh",
    "tools/ci/packages/",
    # The image the proof's guests boot in, not one the base holds.
    "os/Containerfile.os-vm",
)
# The OS images' own sources; a change there is part of the base.
OS_BASE = ("os/", "keys/")
# Read by the layer packer, not by the base: a change applies through the layers it packs.
LAYER_INPUTS = ("os/components.toml", "os/scripts/install-components.py")
# Components whose userspace programs the live medium runs, so a development medium applies
# their layers to its own root. The `installer` component is a boot one (its UI takes effect
# only on a cold boot of the medium) and stays refused with every other boot component.
MEDIUM_COMPONENTS = {"install-helpers"}
# Programs of other components the live medium runs too: the login a ticket makes, the unlock
# from another of the person's devices, the CLI the installer calls, and the medium's own
# daemon (its OS image's `native-runtime-host`).
MEDIUM_BINS = {"tilo", "tilo-crypto", "tilo-auth", "tilo-runtime"}
# Programs that run only in the initramfs of the encrypted root, which no layer reaches.
EARLY_BOOT_BINS = {"tilo-boot-signin", "tilo-rollback"}
# Programs whose initramfs copy is out of reach while a userspace copy is layered: the note
# says which part is not tested.
INITRAMFS_COPIES = {"tilo-auth", "tilo-boot-signin", "tilo-rollback"}


def git(root: Path, *args: str) -> bytes:
    return subprocess.check_output(["git", *args], cwd=root)


def changed_paths(root: Path, base: str) -> list[str]:
    """Every path of this working tree that differs from BASE, committed or not."""
    tracked = git(root, "diff", "--no-renames", "--name-only", "-z", base, "--")
    untracked = git(root, "ls-files", "--others", "--exclude-standard", "-z")
    paths = {p.decode("utf-8", "surrogateescape") for p in (tracked + b"\0" + untracked).split(b"\0") if p}
    return sorted(paths)


def unlisted_host_bins(root: Path) -> set[str]:
    """The server image's programs no os/components.toml entry places: what
    tools/ci/publish/server-binaries.sh builds for it beside its `images = ["host"]` components."""
    def listed(*command: str) -> set[str]:
        return set(subprocess.check_output(command, cwd=root, text=True).split())
    every = listed("bash", "tools/ci/publish/server-binaries.sh", "--list", "host")
    placed = listed("python3", "os/scripts/install-components.py", "--dry-run", "--format", "bins",
                    "--all", "--image", "host")
    if not every or not placed <= every:
        raise SystemExit("server-plan-retry: server-binaries.sh does not build the server image's components")
    return every - placed


def bin_roots(package: dict, root: Path) -> list[tuple[str, Path, bool]]:
    """Each program of PACKAGE: its name, its source root, and whether it owns that directory."""
    out = []
    for target in package["targets"]:
        if "bin" not in target["kind"]:
            continue
        src = Path(target["src_path"]).resolve().relative_to(root.resolve())
        package_src = Path(package["manifest_path"]).resolve().parent.relative_to(root.resolve()) / "src"
        owns_dir = src.name == "main.rs" and src.parent != package_src
        out.append((target["name"], src, owns_dir))
    return out


def link_dependants(packages: dict[str, dict]) -> dict[str, set[str]]:
    """Package -> the workspace packages that link it (normal and build dependencies)."""
    by_manifest = {str(Path(p["manifest_path"]).resolve()): n for n, p in packages.items()}
    reverse: dict[str, set[str]] = {n: set() for n in packages}
    for consumer, pkg in packages.items():
        for dep in pkg.get("dependencies", []):
            if not dep.get("path") or dep.get("kind") == "dev":
                continue
            provider = by_manifest.get(str(Path(dep["path"]).resolve() / "Cargo.toml"))
            if provider:
                reverse[provider].add(consumer)
    return reverse


def every_bin(names: set[str], packages: dict[str, dict], reverse: dict[str, set[str]]) -> set[str]:
    seen, pending = set(names), list(names)
    while pending:
        for dependant in reverse.get(pending.pop(), ()):
            if dependant not in seen:
                seen.add(dependant)
                pending.append(dependant)
    return {t["name"] for n in seen for t in packages[n]["targets"] if "bin" in t["kind"]}


def select(root: Path, base: str, allow_base_drift: bool = False) -> dict:
    metadata = cargo_metadata(root)
    packages, by_dir = package_maps(metadata, root)
    reverse = link_dependants(packages)
    components = tomllib.loads((root / "os/components.toml").read_text(encoding="utf-8"))["component"]
    unlisted = unlisted_host_bins(root)

    affected: set[str] = set()
    direct, outside, refused, base_drift = [], [], [], []
    for path in changed_paths(root, base):
        if path.startswith(DIRECT):
            direct.append(path)
        elif path in LAYER_INPUTS:
            direct.append(path)
        elif path == "Cargo.lock":
            reached = lockfile_change(file_at(root, base, path), (root / path).read_bytes(), metadata)
            if reached is None:
                refused.append({"path": path, "reason": "a lockfile change this cannot attribute"})
            else:
                affected |= every_bin(set(reached) & set(packages), packages, reverse)
        elif path.startswith(OS_BASE):
            entry = {"path": path, "reason": "part of the OS images the base holds"}
            (base_drift if allow_base_drift else refused).append(entry)
        elif (owner := owner_for(path, by_dir)) is not None:
            own = [name for name, src, owns_dir in bin_roots(packages[owner], root)
                   if Path(path) == src or (owns_dir and Path(path).is_relative_to(src.parent))]
            affected |= set(own) if own else every_bin({owner}, packages, reverse)
        elif path in ("Cargo.toml", ".cargo/config.toml", "rust-toolchain.toml"):
            entry = {"path": path, "reason": "builds every program again"}
            (base_drift if allow_base_drift else refused).append(entry)
        else:
            outside.append(path)

    chosen, server, medium, owner_side, notes = [], [], [], [], []
    if affected & unlisted:
        entry = {"component": "server image", "programs": sorted(affected & unlisted),
                 "reason": "the server image builds it outside os/components.toml, so no layer replaces it"}
        (base_drift if allow_base_drift else refused).append(entry)
    for component in components:
        bins = set(component.get("bins", ()))
        hit = bins & affected
        if not hit:
            continue
        name = component["name"]
        images = set(component.get("images", ["os"]))
        if component.get("kind") == "boot":
            # The kernel, the UKI, the bootloader, the installer medium's own UI: each takes
            # effect only on a cold boot of an image the base holds sealed, and a layer
            # replaces files, not a boot.
            entry = {"component": name, "programs": sorted(hit),
                     "reason": "a boot component: it takes effect only on a cold boot, and the image the base holds is sealed"}
            (base_drift if allow_base_drift else refused).append(entry)
            continue
        if hit & EARLY_BOOT_BINS:
            entry = {"component": name, "programs": sorted(hit),
                     "reason": "it runs only in the initramfs of the encrypted root, which no layer reaches"}
            (base_drift if allow_base_drift else refused).append(entry)
            continue
        if any(f.get("layer", component.get("layer", "")).startswith("dev-")
               for f in component.get("files", [])) or component.get("layer", "").startswith("dev-"):
            # The dev tools themselves: the swap mechanism, not what the proof tests.
            entry = {"component": name, "programs": sorted(hit),
                     "reason": "it is the layer mechanism itself"}
            (base_drift if allow_base_drift else refused).append(entry)
            continue
        # The live medium runs the OS image's copies of these: a development medium applies
        # their layers to its own root before the installer starts (a host-image component is
        # the installed server's copy of the same program, never the medium's).
        if "host" not in images and (name in MEDIUM_COMPONENTS or hit & MEDIUM_BINS):
            if name not in chosen:
                chosen.append(name)
            medium.append(name)
            if hit & INITRAMFS_COPIES:
                notes.append({"component": name, "programs": sorted(hit & INITRAMFS_COPIES),
                              "reason": "its initramfs copy (the encrypted root's unlock) is not layered; the medium's and the installed system's userspace copy is"})
            # A vm-scope component goes onto the owner's dev disk through `apply-incoming`;
            # a session-scope one (like `native-runtime-host`) unpacks into the owner profile's
            # layer directory so the headless owner session runs it ahead of /usr.
            if "os" in images and component.get("scope") in ("vm", "session"):
                owner_side.append(name)
            continue
        if "host" in images:
            if name not in chosen:
                chosen.append(name)
            server.append(name)
            continue
        if component.get("scope") != "vm":
            # A session component merges through a machine's own session (the device
            # account); neither guest of this proof runs one the device's steps know.
            entry = {"component": name, "programs": sorted(hit),
                     "reason": "a session component, and neither guest's session is a tilo-vm account"}
            (base_drift if allow_base_drift else refused).append(entry)
            continue
        if name not in chosen:
            chosen.append(name)
        # Each image takes the components os/components.toml places in it (`images`): the
        # owner's dev disk the OS image's, the installed server the server image's.
        if "os" in images:
            owner_side.append(name)
    return {"base": base, "components": chosen, "server": server, "medium": medium,
            "owner": owner_side, "programs": sorted(affected), "direct": direct,
            "outside": outside, "refused": refused, "base_drift": base_drift, "notes": notes}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = parser.add_subparsers(dest="command", required=True)
    s = sub.add_parser("select")
    s.add_argument("--base", required=True)
    s.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[2])
    s.add_argument(
        "--allow-base-drift",
        action="store_true",
        help="swap the layerable components even when a shared crate also reaches "
             "sealed/early-boot/session binaries (those stay at the base commit)",
    )
    args = parser.parse_args()
    print(json.dumps(select(args.root, args.base, allow_base_drift=args.allow_base_drift), indent=1))
    return 0


if __name__ == "__main__":
    sys.exit(main())
