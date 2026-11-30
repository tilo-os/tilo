"""Reading t.toml's `[[cargo]]` families: the packages each one tests."""
from __future__ import annotations

from pathlib import Path
import tomllib

ROOT = Path(__file__).resolve().parents[2]
T_CONFIG = ROOT / "t.toml"


def workspace_packages() -> set[str]:
    members = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["members"]
    names = set()
    for pattern in members:
        for manifest in ROOT.glob(f"{pattern}/Cargo.toml"):
            package = tomllib.loads(manifest.read_text(encoding="utf-8")).get("package", {})
            if "name" in package:
                names.add(package["name"])
    return names


def tested(family: dict, members: set[str]) -> set[str] | None:
    """The packages a `[[cargo]]` family of t.toml tests: the ones it names, or every member but
    the ones it leaves out. `None` for a family whose packages are a nextest filter's to say
    (`-E`), which is not something this test reads."""
    if not family.get("tool") == "nextest" and not any(
        argument in ("--tests", "--lib") for argument in family.get("args", [])
    ):
        # A build with no tests: an `--examples` family runs examples, and a clippy one checks
        # every target without running it. Neither starts a sandbox of its own.
        return None
    if any(argument in ("-E", "--filterset", "--filter-expr") for argument in family.get("args", [])):
        return None
    if "packages" in family:
        return set(family["packages"])
    return members - set(family.get("exclude", []))
