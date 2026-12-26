#!/usr/bin/env python3
"""Stage a single laptop's exported firmware for a local development build."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import tempfile
import zipfile


def raise_walk_error(error):
    # An unreadable subtree could hide a second driver revision.
    raise error


def required_files(profile: str) -> tuple[str, ...]:
    # Only the builder needs the checkout and its hardware definitions.
    from hardware_profile import load_definition

    definition = load_definition(profile)
    names = definition["firmware"]
    if not names or not (definition["devicetree"] or "").startswith("qcom/x1e80100-"):
        raise ValueError(f"{profile} does not take local Snapdragon firmware")
    return tuple(names)


def stage(profile: str, source: Path, root: Path) -> Path:
    return select_files(profile, required_files(profile), [source], root)


def linked(info: os.stat_result) -> bool:
    # Python 3.11 can descend into Windows directory junctions in os.walk.
    return stat.S_ISLNK(info.st_mode) or bool(
        getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
    )


def driver_files(source: Path, root: Path, wanted: dict[str, str]):
    if not source.is_dir() or linked(source.lstat()):
        raise ValueError(f"expected a driver directory at {source}")

    if root.resolve().is_relative_to(source.resolve()):
        raise ValueError("choose an output directory outside the driver directory")

    for directory, children, files in os.walk(source, onerror=raise_walk_error):
        for child in children:
            path = Path(directory) / child
            if linked(path.lstat()):
                raise ValueError(f"cannot verify drivers through a linked directory: {path}")
        for filename in files:
            name = wanted.get(filename.casefold())
            if name is None:
                continue
            path = Path(directory) / filename
            info = path.lstat()
            if not stat.S_ISREG(info.st_mode) or not info.st_size or linked(info):
                raise ValueError(f"expected a nonempty regular file at {path}")
            yield name, path


def select_files(profile: str, names: tuple[str, ...], sources: list[Path], root: Path) -> Path:
    destination = root / profile
    if destination.exists() or destination.is_symlink():
        raise ValueError(f"already staged at {destination}, move it aside before replacing it")
    # One Windows export can contain the same firmware in several driver
    # packages. Compare their contents before accepting a shared filename.
    wanted = {name.casefold(): name for name in names}
    found = {}
    packages = []
    for source in sources:
        package = set()
        for name, path in driver_files(source, root, wanted):
            package.add(name)
            found.setdefault(name, []).append(path)
        packages.append(package)

    # Report all conflicting packages together. Never choose a version by
    # filename order, modification time or the order of --source arguments.
    problems = []
    missing = set(names) - found.keys()
    if missing:
        problems.append("missing firmware: " + ", ".join(sorted(missing)))

    # Don't accidentally assemble a DSP and its device tree from separate
    # selections. The package release still needs to be checked on the laptop.
    for dsp in ("adsp", "cdsp"):
        image = f"qc{dsp}8380.mbn"
        for tree in (f"{dsp}_dtbs.elf", f"{dsp}_dtb.mbn"):
            pair = {image, tree}
            if pair <= found.keys() and not any(pair <= package for package in packages):
                problems.append(f"select one driver folder containing both {image} and {tree}")

    with tempfile.TemporaryDirectory(dir=root) as scratch:
        staged = Path(scratch) / profile
        staged.mkdir(mode=0o700)
        hashes = {}
        for name, paths in sorted(found.items()):
            first, *copies = sorted(paths)
            data = first.read_bytes()
            if any(other.read_bytes() != data for other in copies):
                problems.append(f"choose one driver revision for {name}")
                continue
            (staged / name).write_bytes(data)
            hashes[name] = hashlib.sha256(data).hexdigest()
        if problems:
            folders = {}
            for name, paths in found.items():
                for path in paths:
                    folders.setdefault(path.parent, set()).add(name)
            if folders:
                problems.append("Driver folders containing requested files:")
                for folder, files in sorted(folders.items()):
                    problems.append(f"  {folder}  ({', '.join(sorted(files))})")
                problems.append("Run the collector with --source FOLDER for each driver package "
                                "from the same release on this laptop.")
            raise ValueError("\n".join(problems))
        manifest = {"schema_version": 1, "profile": profile, "files": hashes}
        (staged / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
        staged.rename(destination)
    return destination


def driver_inf(system: Path, name: str) -> Path:
    """Map Windows' published OEM name to the original INF in the Driver Store."""
    import ctypes
    from ctypes import wintypes

    setup = ctypes.WinDLL(str(system / "setupapi.dll"), use_last_error=True)
    locate = setup.SetupGetInfDriverStoreLocationW
    locate.argtypes = (wintypes.LPCWSTR, ctypes.c_void_p, wintypes.LPCWSTR,
                       wintypes.LPWSTR, wintypes.DWORD, wintypes.LPDWORD)
    locate.restype = wintypes.BOOL
    path = ctypes.create_unicode_buffer(wintypes.MAX_PATH)
    if not locate(name, None, None, path, len(path), None):
        raise ctypes.WinError(ctypes.get_last_error())
    return Path(path.value)


# Microsoft reuses the laptop model name and firmware filenames across sizes.
# https://learn.microsoft.com/surface/surface-system-sku-reference
SURFACES = {
    "x1e80100-microsoft-romulus13": ("Surface Laptop 7 (13.8-inch)", (
        "surface_laptop_7th_edition_2036", "surface_laptop_7th_edition_for_business_2036")),
    "x1e80100-microsoft-romulus15": ("Surface Laptop 7 (15-inch)", (
        "surface_laptop_7th_edition_2037", "surface_laptop_7th_edition_for_business_2037")),
    "x1e80100-microsoft-denali-oled": ("Surface Pro 11 (OLED only)", (
        "surface_pro_11th_edition_2076", "surface_pro_11th_edition_for_business_2085")),
}


def windows_query(system: Path, query: str, action: str, timeout: int) -> str:
    powershell = system / "WindowsPowerShell/v1.0/powershell.exe"
    try:
        result = subprocess.run([powershell, "-NoProfile", "-NonInteractive", "-Command", query],
                                capture_output=True, timeout=timeout)
    except subprocess.TimeoutExpired as error:
        raise ValueError(f"Windows took too long to {action}") from error
    if result.returncode or not result.stdout.strip() or not result.stdout.isascii():
        raise ValueError(f"Windows couldn’t {action}")
    return result.stdout.decode("ascii").lower()


def check_surface(system: Path, profile: str) -> None:
    query = (r"(Get-CimInstance -Namespace root\wmi -ClassName MS_SystemInformation "
             r"-Property SystemSKU -ErrorAction Stop).SystemSKU")
    sku = windows_query(system, query, "identify this Surface", 15).strip()
    expected, accepted = SURFACES[profile]
    if sku in accepted:
        return
    for model, codes in SURFACES.values():
        if sku in codes:
            raise ValueError(f"This collector is for {expected}. Choose {model} in the installation guide.")
    raise ValueError(f"Windows didn’t identify this computer as {expected}. Check the model in System Information.")


# The same firmware filenames occur on different laptops. Check the computer
# running the collector before touching the Driver Store or a manual export.
# Only these public labels, never raw firmware strings, appear in errors.
WINDOWS_MODELS = {
    "x1e80100-asus-vivobook-s15": ("ASUS", "S5507QA"),
    "x1e80100-asus-zenbook-a14": ("ASUS", "UX3407RA"),
    "x1e80100-dell-inspiron-14-plus-7441": ("Dell", "Inspiron 14 Plus 7441"),
    "x1e80100-dell-latitude-7455": ("Dell", "Latitude 7455"),
    "x1e80100-hp-elitebook-ultra-g1q": ("HP", "EliteBook Ultra G1q"),
    "x1e80100-hp-omnibook-x14": ("HP", "OmniBook X 14-fe0"),
    "x1e80100-medion-sprchrgd-14-s1": ("Medion", "SPRCHRGD 14 S1"),
}


def check_laptop(system: Path, profile: str) -> None:
    if profile in SURFACES:
        check_surface(system, profile)
        return
    query = ("$cs = Get-CimInstance -ClassName Win32_ComputerSystem "
             "-Property Manufacturer,Model -ErrorAction Stop; $cs.Manufacturer; $cs.Model")
    fields = windows_query(system, query, "identify this laptop", 15).splitlines()
    if len(fields) != 2 or profile not in WINDOWS_MODELS:
        raise ValueError("Check the laptop manufacturer and model in System Information.")
    vendor, model = (" ".join(field.split()) for field in fields)
    vendor = {"asustek computer inc.": "asus", "dell inc.": "dell"}.get(vendor, vendor)
    model = model.removeprefix(vendor + " ")
    if vendor == "hp":
        model = {
            "elitebook ultra g1q 14 inch notebook pc": "elitebook ultra g1q",
            "omnibook x 14-fe0xxx": "omnibook x 14-fe0",
        }.get(model, model)
    # ASUS repeats its model number after an underscore. Match a complete
    # code, and refuse conflicting codes rather than guessing from order.
    codes = re.split(r"[^a-z0-9-]+", model) if vendor == "asus" else [model]
    matches = [key for key, (brand, product) in WINDOWS_MODELS.items()
               if brand.lower() == vendor and product.lower() in codes]
    if matches == [profile]:
        return
    expected = " ".join(WINDOWS_MODELS[profile])
    if len(matches) == 1:
        actual = " ".join(WINDOWS_MODELS[matches[0]])
        raise ValueError(f"This collector is for {expected}. Choose {actual} in the installation guide.")
    raise ValueError(f"Windows didn’t identify this computer as {expected}. Check the model in System Information.")


def installed_packages(system: Path, root: Path) -> list[Path]:
    # FileRepository also keeps packages for rollback. Only follow INFs bound
    # to present devices, never a guess based on the newest directory or file.
    store = system / "DriverStore/FileRepository"
    if root.resolve().is_relative_to(store.resolve()):
        raise ValueError("move the collector outside the Driver Store")
    query = (
        "$ErrorActionPreference = 'Stop'; "
        "Get-PnpDevice -PresentOnly | Get-PnpDeviceProperty -KeyName DEVPKEY_Device_DriverInfPath | "
        "ForEach-Object { $_.Data } | Where-Object { $_ -match '^oem[0-9]+[.]inf$' }"
    )
    inventory = windows_query(system, query, "list the drivers for connected devices", 60)
    names = set(inventory.splitlines())
    if not names or not all(re.fullmatch(r"oem[0-9]+\.inf", name) for name in names):
        raise ValueError("Windows didn’t return a usable list of installed drivers")
    packages = set()
    for name in sorted(names):
        folder = driver_inf(system, name).parent
        if folder.parent != store or folder.name in (".", "..") or linked(folder.lstat()):
            raise ValueError(f"unexpected Driver Store location for {name}")
        packages.add(folder)
    return sorted(packages)


def collect(profile: str, names: tuple[str, ...]):
    """Entry point for the portable archive. No profile selection on the laptop."""
    parser = argparse.ArgumentParser(description=f"Collect local firmware for {profile}")
    parser.add_argument("--source", type=Path, action="append", metavar="FOLDER",
                        help="use a driver export or repeat for selected driver folders from this laptop")
    args = parser.parse_args()
    system = None
    root = Path(sys.argv[0]).resolve().parent
    if sys.platform == "win32":
        if not os.environ.get("SystemRoot"):
            parser.error("Windows didn’t provide its system folder")
        system = Path(os.environ["SystemRoot"]) / "System32"
        # A driver export cannot resolve an identity mismatch. Don't suggest
        # --source on this error or let it bypass the check on the laptop.
        try:
            check_laptop(system, profile)
        except (ValueError, OSError) as error:
            parser.exit(1, f"{error}\nNo firmware was copied.\n")
    try:
        sources = args.source
        if not sources:
            if system is None:
                parser.error("run on the Windows laptop or select a driver export with --source")
            sources = installed_packages(system, root)
        output = select_files(profile, names, sources, root)
    except (ValueError, OSError) as error:
        hint = "" if args.source else "For a manual driver export, run this collector with --source FOLDER.\n"
        parser.exit(1, f"Cannot collect firmware for {profile}: {error}\n{hint}")
    print(f"Copy this folder to the private builder: {output}")


def make_collector(profile: str, root: Path) -> Path:
    names = required_files(profile)
    path = root / f"collect-{profile}.pyz"
    # A local build must match the published collector byte for byte, even
    # after checkout on a different OS. Never pack the checkout or an export.
    selector = Path(__file__).read_text(encoding="utf-8")
    entry = f"from stage_board_firmware import collect\ncollect({profile!r}, {names!r})\n"
    with zipfile.ZipFile(path, "x") as archive:
        for name, source in (("stage_board_firmware.py", selector), ("__main__.py", entry)):
            member = zipfile.ZipInfo(name, date_time=(1980, 1, 1, 0, 0, 0))
            member.create_system = 3  # Unix, including on a Windows builder.
            member.external_attr = (stat.S_IFREG | 0o644) << 16
            archive.writestr(member, source.encode("utf-8"))
    return path


if __name__ == "__main__":
    from hardware_profile import PROFILES_DIR

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("profile")
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("source", nargs="?", type=Path, help="driver export from this exact laptop")
    mode.add_argument("--collector", action="store_true", help="create a portable .pyz for this model")
    parser.add_argument("--output-dir", type=Path,
                        help="existing private directory (default: current directory for a collector, "
                             "os/hardware/firmware for staged files)")
    args = parser.parse_args()
    try:
        if args.collector:
            print(make_collector(args.profile, args.output_dir or Path.cwd()))
        else:
            print(stage(args.profile, args.source, args.output_dir or PROFILES_DIR.parent / "firmware"))
    except (ValueError, OSError) as error:
        parser.exit(1, f"cannot stage firmware: {error}\n")
