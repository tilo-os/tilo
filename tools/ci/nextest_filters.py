#!/usr/bin/env python3
"""Print the shared nextest filtersets as GITHUB_ENV lines.

.config/nextest-filters.toml holds the filters a workflow and the CI wrapper compose; each key
becomes an upper-case `<KEY>_FILTER=<filterset>` line with whitespace folded to single spaces.
The visual goldens' filter is nextest.toml's `gpu-golden` override, where nextest applies it, and
is printed from there as `GOLDEN_FILTER`.
"""
from __future__ import annotations

from pathlib import Path
import sys
import tomllib

CONFIG = Path(__file__).resolve().parents[2] / ".config"
FILTERS = CONFIG / "nextest-filters.toml"
NEXTEST = CONFIG / "nextest.toml"


def golden() -> str:
    """The filter of nextest.toml's `gpu-golden` override."""
    config = tomllib.loads(NEXTEST.read_text(encoding="utf-8"))
    filters = [rule["filter"] for rule in config["profile"]["default"].get("overrides", [])
               if rule.get("test-group") == "gpu-golden"]
    if len(filters) != 1:
        raise SystemExit(f"{NEXTEST}: expected one gpu-golden override, found {len(filters)}")
    return " ".join(filters[0].split())


def filters(path: Path = FILTERS) -> dict[str, str]:
    data = tomllib.loads(path.read_text(encoding="utf-8"))
    found = {f"{key.upper()}_FILTER": " ".join(value.split()) for key, value in data.items()}
    return {"GOLDEN_FILTER": golden(), **found}


def main() -> int:
    for name, value in filters().items():
        print(f"{name}={value}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
