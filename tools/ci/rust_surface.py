#!/usr/bin/env python3
"""Whether a change to a package's files can change what the packages built on it compile against.

A dependant compiles against a library's public items: their names, signatures, fields, variants,
trait items and impls, the macros it exports and what its manifest and build script decide. A
change to a function body, a private item, a test or a binary target leaves all of those as they
were, and no dependant's compile can break on it. The pre-push lint compiles a changed package's
dependants only when its change can reach them; t's clippy and check families compile every
package on main either way, so what this misses is named on the commit that broke it.

The reading is of lines, not a parse, and errs towards "it can": a changed line that declares
something public, an attribute, a potentially visible impl or a macro, a line inside a public
struct, enum, union or trait, and a line in a public function's signature all count. What it
cannot see is a change whose reach shows only after type checking - a private field that takes
a public type's `Send` away, a public generic function whose body stops compiling for a
dependant's type - and those are rare enough to leave to main's families.
"""
from __future__ import annotations

from pathlib import Path, PurePosixPath
import re
import subprocess
import tomllib

from policy import rust_source

# A line that declares an item another crate can name, or changes how one is built: `pub` that is
# not `pub(crate)`, `pub(super)`, `pub(self)` or `pub(in …)`, an attribute other than a test one,
# an impl block, a macro definition or an exported symbol.
PUBLIC = re.compile(r"\bpub\b(?!\s*\(\s*(?:crate|super|self|in\b))")
ATTRIBUTE = re.compile(r"^#!?\[")
TEST_ATTRIBUTE = re.compile(r"^#\[(?:cfg\(test\)|test|tokio::test\b|.*::test\b)")
DOC_ATTRIBUTE = re.compile(r"^#!?\[(?:doc\b|allow\(|expect\(|must_use\b|inline\b)")
INHERENT = re.compile(r"impl[ \t]+(\w+)[ \t]*\{[ \t]*")
SURFACE_LINE = re.compile(r"^(?:(?:unsafe\s+)?impl\b|macro_rules!|extern\b)")
# The item headers Git's own Rust diff driver uses for a hunk's context: the nearest one before a
# changed line is the item it is in.
ITEM = re.compile(r"^[\t ]*((pub(\([^)]+\))?[\t ]+)?((async|const|unsafe|extern([\t ]+\"[^\"]+\"))"
                  r"[\t ]+)*(struct|enum|union|mod|trait|fn|impl|macro_rules!)[<! \t]+[^;]*)$")
# An item whose body is part of what dependants compile against: a public type's fields and
# variants, a public trait's items, a macro's rules, an impl's associated types and consts.
PUBLIC_BODY = re.compile(r"^\s*pub(?!\s*\()\s+(?:unsafe\s+)?(?:struct|enum|union|trait)\b")
MACRO_BODY = re.compile(r"^\s*macro_rules!")
TRAIT_IMPL = re.compile(r"^\s*(?:unsafe\s+)?impl\b.*\bfor\b")
IMPL_ITEM = re.compile(r"^(?:type|const)\b")
PUBLIC_FN = re.compile(r"^\s*pub(?!\s*\()\s+(?:(?:async|const|unsafe|extern\s+\"[^\"]+\")\s+)*fn\b")
HUNK = re.compile(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@")


def internal_path(relative: PurePosixPath) -> bool:
    """Whether a file of a package is one no dependant builds: tests, benches, examples, binaries."""
    parts = relative.parts
    name = relative.name
    return (
        bool(set(parts[:-1]) & {"tests", "benches", "examples"})
        or name == "tests.rs"
        or name.endswith("_tests.rs")
        or relative.as_posix() == "src/main.rs"
        or parts[:2] == ("src", "bin")
    )


def _text(root: Path, revision: str, path: str) -> list[str]:
    shown = subprocess.run(["git", "show", f"{revision}:{path}"], cwd=root,
                           capture_output=True, check=False)
    if shown.returncode != 0:
        return []
    return shown.stdout.decode(errors="replace").splitlines()


def _header(lines: list[str], index: int) -> int | None:
    """The line of the nearest item header before line `index` (0-based), or None."""
    for at in range(index - 1, -1, -1):
        if ITEM.match(lines[at]):
            return at
    return None


def _in_signature(lines: list[str], header: int, index: int) -> bool:
    """Whether line `index` is part of the function signature that starts at line `header`."""
    for at in range(header, len(lines)):
        if at == index:
            return True
        if "{" in lines[at] or lines[at].rstrip().endswith(";"):
            return False
    return False


def line_reaches(lines: list[str], index: int) -> bool:
    """Whether changing line `index` of a source can change what a dependant compiles against."""
    text = lines[index].strip()
    if not text or text.startswith(("//", "/*")):
        return False
    if PUBLIC.search(text) or SURFACE_LINE.match(text):
        return True
    if ATTRIBUTE.match(text) and not TEST_ATTRIBUTE.match(text) and not DOC_ATTRIBUTE.match(text):
        return True
    header = _header(lines, index)
    if header is None:
        return False
    item = lines[header]
    if PUBLIC_BODY.match(item) or MACRO_BODY.match(item):
        return True
    if TRAIT_IMPL.match(item) and IMPL_ITEM.match(text):
        return True
    return bool(PUBLIC_FN.match(item)) and _in_signature(lines, header, index)


def _private_helper(lines: list[str], index: int, changed: range) -> bool:
    """A private type and its whole inherent impl added or removed together.

    A receiver change alone can move unchanged public methods. Leave it, trait
    impls, generated items and any uncertain boundary to the dependant build.
    """
    header = INHERENT.fullmatch(lines[index])
    if not header:
        return False
    # Lex before matching braces: a comment or literal can contain a whole item.
    code = rust_source.code_only("\n".join(lines) + "\n")
    start = sum(len(line) + 1 for line in lines[:changed.start])
    at = start + sum(len(line) + 1 for line in lines[changed.start:index])
    end = at + sum(len(line) + 1 for line in lines[index:changed.stop])
    name = re.escape(header[1])
    declaration = re.compile(rf"^(?:struct|enum)\s+{name}\s*\{{", re.MULTILINE).search(code, start, at)
    if not declaration or not code.startswith("impl", at):
        return False
    before = code[:declaration.start()].rstrip()
    if before and not before.endswith((";", "}")):
        return False
    if any(before.count(left) != before.count(right) for left, right in rust_source.CLOSERS.items()):
        return False
    after_type = rust_source.matching(code, declaration.end() - 1)
    if after_type > at or code[after_type:at].strip():
        return False
    close = rust_source.matching(code, at + header[0].index("{"))
    # Git can align a previous item's closing brace with this one. No
    # unchanged method or other item may fall outside the changed lines.
    if close >= end and code[end:close] != "}":
        return False
    return not re.search(r"\bpub\b|#|\w\s*!", code[at:close])


def source_reaches(root: Path, base: str, head: str, path: str) -> bool:
    """Whether a Rust source's change from `base` to `head` can reach a dependant's compile."""
    diff = subprocess.run(["git", "diff", "--unified=0", "--no-renames", "--no-color",
                           f"{base}..{head}", "--", path],
                          cwd=root, capture_output=True, text=True, check=False)
    if diff.returncode != 0:
        return True
    old, new = _text(root, base, path), _text(root, head, path)
    for line in diff.stdout.splitlines():
        found = HUNK.match(line)
        if not found:
            continue
        old_start, old_count = int(found.group(1)), int(found.group(2) or 1)
        new_start, new_count = int(found.group(3)), int(found.group(4) or 1)
        for side, start, count in ((old, old_start, old_count), (new, new_start, new_count)):
            changed = range(start - 1, start - 1 + count)
            for index in changed:
                if index >= len(side):
                    return True
                if line_reaches(side, index) and not _private_helper(side, index, changed):
                    return True
    return False


_INTERNAL_MANIFEST_KEYS = ("test", "bench", "example", "dev-dependencies")


def _manifest_surface(text: str) -> dict | None:
    """The parts of a package's Cargo.toml that dependants compile against: everything except
    tests, benches, examples, and dev-dependencies."""
    if not text:
        return None
    try:
        parsed = tomllib.loads(text)
    except ValueError:
        return None
    surface = {k: v for k, v in parsed.items() if k not in _INTERNAL_MANIFEST_KEYS}
    if isinstance(surface.get("target"), dict):
        targets = {}
        for cfg, table in surface["target"].items():
            if isinstance(table, dict):
                cleaned = {k: v for k, v in table.items() if k != "dev-dependencies"}
                if cleaned:
                    targets[cfg] = cleaned
            else:
                targets[cfg] = table
        if targets:
            surface["target"] = targets
        else:
            surface.pop("target", None)
    return surface


def manifest_reaches(root: Path, base: str, head: str, path: str) -> bool:
    """Whether a Cargo.toml change from `base` to `head` can reach a dependant's compile."""
    old = _manifest_surface("\n".join(_text(root, base, path)))
    new = _manifest_surface("\n".join(_text(root, head, path)))
    return old is None or new is None or old != new


def change_reaches(root: Path, base: str, head: str, package_dir: str,
                   files: list[str]) -> bool:
    """Whether a package's changed files can change what its dependants compile against.

    `files` are repository paths inside `package_dir`. A non-Rust file - a build
    script's input, a file a macro reads - counts as reaching them, as does the build script.
    A Cargo.toml edit counts unless it changes only internal targets (`[[test]]`, `[[bench]]`,
    `[[example]]`) or `[dev-dependencies]`.
    """
    for path in files:
        relative = PurePosixPath(path).relative_to(package_dir) if package_dir not in ("", ".") \
            else PurePosixPath(path)
        if internal_path(relative):
            continue
        if relative.as_posix() == "Cargo.toml":
            if manifest_reaches(root, base, head, path):
                return True
            continue
        if not path.endswith(".rs") or relative.name == "build.rs":
            return True
        if source_reaches(root, base, head, path):
            return True
    return False
