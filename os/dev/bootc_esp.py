"""Read the one bootc deployment on a freshly installed development ESP."""
import re
import subprocess


def selected_uki(entries):
    names = list(entries.glob("*.conf"))
    if len(names) != 1:
        raise ValueError("expected one bootc entry on the new disk")
    entry = names[0]
    if entry.is_symlink() or not entry.is_file() or entry.stat().st_size > 16384:
        raise ValueError("invalid bootc entry")
    fields = [line.split() for line in entry.read_text(encoding="utf-8").splitlines()]
    targets = [parts for parts in fields if parts and parts[0] in ("uki", "linux", "efi")]
    if len(targets) != 1 or len(targets[0]) != 2 or targets[0][0] != "uki":
        raise ValueError("bootc entry must select exactly one UKI")
    path = targets[0][1]
    match = re.fullmatch(r"/EFI/Linux/bootc/bootc_composefs-([0-9a-f]{128})[.]efi", path)
    if not match:
        raise ValueError("bootc entry must select a composefs UKI")
    return path, match[1]


def extract_boot(image, destination):
    """Use mtools so neither a mount nor a loop device is needed."""
    entries = destination / "loader/entries"
    entries.mkdir(parents=True)
    command = ["mcopy", "-i", str(image)]
    subprocess.run([*command, "::/loader/entries/*.conf", entries], check=True, timeout=60)
    path, digest = selected_uki(entries)
    target = destination / path.lstrip("/")
    target.parent.mkdir(parents=True)
    subprocess.run([*command, "::" + path, target], check=True, timeout=60)
    return target, digest
