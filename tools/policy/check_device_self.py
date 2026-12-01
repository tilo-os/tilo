#!/usr/bin/env python3
"""Keep the device's own capability made only from its key, at the starts that hold it.

`DeviceSelf` is what lets the device read and write its own records as itself
rather than for an app. Its only constructor takes the device's signing key, so
holding one means holding the key. Production code makes one only where that
key is at hand, at the device's starts:

- `crates/core/tilo-runtime/src/device/services.rs` (`open_workspaces`, the
  daemon's start);
- `crates/core/tilo-runtime/src/device/keep/server.rs` (a server's start);
- `crates/core/tilo-runtime/src/device/take_work.rs` (a work-taking member's
  start).

Test code may make one from a fixture key: a test file, a `#[cfg(test)]` item,
or an item a `test`-naming `#[cfg(...)]` guards. A production call anywhere
else would make a capability no device's key stands behind.
"""

from __future__ import annotations

import argparse
import re
import sys
from dataclasses import dataclass
from pathlib import Path

_POLICY_DIR = str(Path(__file__).resolve().parent)
if _POLICY_DIR not in sys.path:
    sys.path.insert(0, _POLICY_DIR)
from judged import add_staged_argument, judged  # noqa: E402
import rust_source  # noqa: E402
import rust_test_sources  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]

# The device's starts, and the only production code that holds its signing key to make one.
STARTS = frozenset(
    {
        "crates/core/tilo-runtime/src/device/services.rs",
        "crates/core/tilo-runtime/src/device/keep/server.rs",
        "crates/core/tilo-runtime/src/device/take_work.rs",
    }
)
# The constructor, as a declaration, which is no call and is not judged.
DEFINITION = re.compile(r"^\s*(?:pub(?:\s*\([^)]*\))?\s+)?fn\s+of_the_device_key\b")
CALL = re.compile(r"\bof_the_device_key\s*\(")
# A `#[cfg(...)]` attribute; the items naming `test` in it are test code, as is
# `#[cfg(test)]` itself. `rust_source.blank_test_items` already blanks the latter;
# this catches `#[cfg(any(test, feature = "test-support"))]` and its kin, and a
# module's own `#![cfg(...)]`, which makes its whole file test code.
CFG = re.compile(r"#(!?)\[cfg\(([^\[\]]*)\)\]")


@dataclass(frozen=True)
class Violation:
    path: str
    line: int
    what: str

    def __str__(self) -> str:
        return (
            f"{self.path}:{self.line}: {self.what}\n"
            "  Why: holding a DeviceSelf means holding the device's signing key, so production\n"
            "  code makes one only at the device's starts.\n"
            "  Fix: take the DeviceSelf the start handed down, or make one at a start that holds\n"
            "  the key."
        )


def test_gated(code: str) -> str:
    """`code` with its test code and `test`-naming `#[cfg(...)]` items blanked, newlines kept."""
    out = list(rust_source.blank_test_items(code))
    at = 0
    while found := CFG.search(code, at):
        if re.search(r"\btest\b", found.group(2)):
            if found.group(1):
                # A module's own `#![cfg(...)]` naming test gates its whole file.
                return "".join(c if c == "\n" else " " for c in code)
            end = rust_source.test_item_end(code, found.start())
            for i in range(found.start(), end):
                if out[i] != "\n":
                    out[i] = " "
            at = end
        else:
            at = found.end()
    return "".join(out)


def violations(relative: Path, code: str) -> list[Violation]:
    """The production calls in `code` that no device start stands behind."""
    tests = rust_test_sources.test_code(relative, code)
    gated = test_gated(code)
    found: list[Violation] = []
    for call in CALL.finditer(code):
        start = call.start()
        line_start = code.rfind("\n", 0, start) + 1
        line_end = code.find("\n", start)
        line = code[line_start : line_end if line_end != -1 else len(code)]
        if DEFINITION.match(line):
            continue
        # A test file, a `#[cfg(test)]`/`#[test]` item, or a test-gated item.
        if tests[start] != " " or gated[start] != code[start]:
            continue
        if relative.as_posix() in STARTS:
            continue
        found.append(
            Violation(
                relative.as_posix(),
                rust_source.line_number(code, start),
                "production code makes a DeviceSelf here, away from the device's starts",
            )
        )
    return found


def audit(root: Path = ROOT, staged: bool = False) -> list[Violation]:
    """Every production call of the constructor that no device start stands behind."""
    found: list[Violation] = []
    for relative, code in judged(root, staged).sources(*rust_test_sources.SCANNED):
        if not rust_test_sources.own_workspace(relative, root):
            continue
        if "of_the_device_key" in code:
            found.extend(violations(relative, code))
    return found


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    add_staged_argument(parser)
    args = parser.parse_args()
    found = audit(ROOT, args.staged)
    for violation in found:
        print(violation)
    if found:
        return 1
    print(
        "The device's own capability is made only from its key, at its starts",
        file=sys.stderr,
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
