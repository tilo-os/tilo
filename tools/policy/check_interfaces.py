#!/usr/bin/env python3
"""One version number per interface, bumped whenever the interface breaks.

Tilo has seven interfaces between separately updated parts: app and shell
(``shell-ui``), app and runtime (``runtime``), app and messaging service
(``messaging``), device and device (``peer``), session and app keeper
(``app-keeper``), host CLI and guest daemon (``vm``) and the store's package
formats (``package``). Each one has a single version
number in the code and a committed schema, ``interface.toml`` in the crate
that owns the number, written from the code the way ``tilolang surface``
writes an app's ``surface.toml``. Two sides speak to each other only when
their numbers are equal (docs/architecture/compatibility.md); there is no
negotiation and no code for an older number, except the runtime interface,
which the image serves from an ``oldest`` number to its current one so an app
built against either runs.

``check`` (the pre-commit hook and the repository policy suite) fails when a
committed schema differs from what the code declares, when the version the
file records is not the one the code and the image's
``system-interfaces.toml`` carry, when the image serves an interface from
another oldest version than the code declares, or when an app's manifest asks
for a version the image does not serve.

``against BASE`` (the ``changes`` check, against main) fails when the schema
the code declares changed incompatibly since BASE's code without a higher
version; both are read by this extractor, so a change to how a schema is
written is never taken for a change to the interface. An added optional field
of a JSON or TOML message, a new type, and a postcard field under another name
that keeps its position and type are compatible; everything else that changes
what one side sends or reads is not.

``write`` rewrites every ``interface.toml`` from the code, keeping the
authored header (where the version lives, the sources, the roots, the opaque
types).

The schema is read from the Rust sources themselves: every struct, enum and
type alias reachable from the interface's root types through the listed
source files, with the serde attributes that change the wire form. A type the
sources do not define must be a known standard type or be listed under
``[opaque]`` with what it is, so nothing on the wire goes unexamined by
accident.

``words`` names constant lists of strings in the code (``file:CONST``, as
``version_const`` is named) that both sides hold alike though no type carries
them: the keywords a declared shape may use travel inside a string, and a
side that does not know a word refuses what the other wrote with it. A list
is written like an enum, a line for each word, so a word added or gone needs
a higher version; a list recorded for the first time is a new type.

``imports`` names the file whose ``imports! { ... }`` table is the wasm
imports the host offers, read from the host's own definitions: a module names
an import and passes its parameters, so an import the host does not hold, or
one whose signature changed, is a module that cannot be linked. The table is
written like a word list, a line for each import and its signature, so an
import added, gone or retyped needs a higher version; a table recorded for
the first time is a new type.

A root may be a payload the frames carry as JSON text inside a string (an
app's action directory page): the string is opaque to the frame, but what
each side reads out of it is the interface all the same, so it is a root of
its own. ``written_as`` names a ``with`` module that writes a field as
another type than the field holds (``{ replaces = "Held", by = "Carried" }``):
the schema records and follows the carried type, so a change to the held
type alone moves nothing, and a field that stops going through the module
shows as the change of wire it is. Two types of one name are both recorded,
the one of the earliest listed source under its name and the other as
``Name@path``.

``json_roots`` names roots the interface carries as JSON although its
``encoding`` is a compact format: a socket can carry two protocols, and this
check judges every root by the interface's encoding either way, since the
stricter rules catch every break the looser one allows
(``check_wire_attributes.py`` reads it to leave those roots out).
"""

from __future__ import annotations

import argparse
import re
import subprocess
import sys
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FILE = "interface.toml"
SYSTEM_INTERFACES = "os/usr/share/tilo/system-interfaces.toml"
HEADER = (
    "# Written by `python3 tools/policy/check_interfaces.py write` from the code;\n"
    "# review a change here like an API change (docs/architecture/compatibility.md).\n"
    "# Everything above [schema] is authored; [schema] and `version` are written.\n\n"
)

# Types every Rust program has; they carry their arguments' schema.
STANDARD = {
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128",
    "isize", "f32", "f64", "bool", "char", "str", "String", "Vec", "Option", "Box",
    "Arc", "Rc", "Cow", "BTreeMap", "BTreeSet", "HashMap", "HashSet", "VecDeque",
    "Result", "PathBuf", "Path", "Self", "Duration", "SystemTime", "NonZeroU8", "NonZeroU16", "NonZeroU32",
    "NonZeroU64", "NonZeroUsize",
}
ENCODINGS = ("json", "postcard")


class InterfaceError(Exception):
    """A schema could not be read from the code."""



@dataclass(frozen=True)
class Token:
    kind: str  # ident, punct, str, lit, lifetime
    text: str


_IDENT = re.compile(r"(?:r#)?[A-Za-z_][A-Za-z0-9_]*")
_NUMBER = re.compile(r"[0-9][0-9A-Za-z_.]*")
_RAW_STR = re.compile(r'b?r(#*)"')


def tokenize(text: str) -> list[Token]:
    """Rust tokens without comments; string contents are kept, unescaped
    only as far as attribute values need."""
    tokens: list[Token] = []
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        if c.isspace():
            i += 1
            continue
        if text.startswith("//", i):
            end = text.find("\n", i)
            i = n if end < 0 else end
            continue
        if text.startswith("/*", i):
            depth, i = 1, i + 2
            while i < n and depth:
                if text.startswith("/*", i):
                    depth, i = depth + 1, i + 2
                elif text.startswith("*/", i):
                    depth, i = depth - 1, i + 2
                else:
                    i += 1
            continue
        raw = _RAW_STR.match(text, i)
        if raw:
            hashes = raw.group(1)
            start = raw.end()
            end = text.find('"' + hashes, start)
            if end < 0:
                raise InterfaceError("unterminated raw string")
            tokens.append(Token("str", text[start:end]))
            i = end + 1 + len(hashes)
            continue
        if c == '"' or text.startswith('b"', i):
            j = i + (2 if c == "b" else 1)
            out = []
            while j < n and text[j] != '"':
                if text[j] == "\\":
                    out.append(text[j + 1] if j + 1 < n else "")
                    j += 2
                else:
                    out.append(text[j])
                    j += 1
            tokens.append(Token("str", "".join(out)))
            i = j + 1
            continue
        if c == "'" or text.startswith("b'", i):
            j = i + (2 if c == "b" else 1)
            # A char literal closes within a few characters; a lifetime does not.
            close = text.find("'", j + 1)
            body = text[j:close] if close > 0 else ""
            if close > 0 and (len(body) == 1 or (body.startswith("\\") and len(body) <= 10)):
                tokens.append(Token("lit", text[i : close + 1]))
                i = close + 1
                continue
            ident = _IDENT.match(text, j)
            if ident:
                tokens.append(Token("lifetime", "'" + ident.group(0)))
                i = ident.end()
                continue
        ident = _IDENT.match(text, i)
        if ident:
            word = ident.group(0)
            tokens.append(Token("ident", word[2:] if word.startswith("r#") else word))
            i = ident.end()
            continue
        number = _NUMBER.match(text, i)
        if number:
            tokens.append(Token("lit", number.group(0)))
            i = number.end()
            continue
        for punct in ("::", "->", "=>"):
            if text.startswith(punct, i):
                tokens.append(Token("punct", punct))
                i += len(punct)
                break
        else:
            tokens.append(Token("punct", c))
            i += 1
    return tokens


OPEN = {"(": ")", "[": "]", "{": "}"}


def matching(tokens: list[Token], i: int) -> int:
    """Index of the bracket closing the one at `i`."""
    depth = 0
    for j in range(i, len(tokens)):
        t = tokens[j]
        if t.kind != "punct":
            continue
        if t.text in OPEN:
            depth += 1
        elif t.text in (")", "]", "}"):
            depth -= 1
            if depth == 0:
                return j
    raise InterfaceError("unbalanced brackets")


def split_top(tokens: list[Token], sep: str = ",") -> list[list[Token]]:
    """`tokens` split at `sep` outside any bracket or generic argument list."""
    parts: list[list[Token]] = [[]]
    depth = 0
    for i, t in enumerate(tokens):
        if t.kind == "punct":
            if t.text in OPEN:
                depth += 1
            elif t.text in (")", "]", "}"):
                depth -= 1
            elif t.text == "<":
                depth += 1
            elif t.text == ">" and not (i and tokens[i - 1].text == "-"):
                depth -= 1
            elif t.text == sep and depth == 0:
                parts.append([])
                continue
        parts[-1].append(t)
    return [part for part in parts if part]



@dataclass
class Serde:
    """The serde attributes of one item, field or variant."""

    flags: set[str] = field(default_factory=set)
    values: dict[str, str] = field(default_factory=dict)

    def merge(self, tokens: list[Token]) -> None:
        for part in split_top(tokens):
            key = part[0].text
            if len(part) >= 3 and part[1].text == "=":
                self.values[key] = part[2].text
            elif len(part) >= 2 and part[1].text == "(":
                # rename(serialize = "a", deserialize = "b"): the reader's name.
                inner = Serde()
                inner.merge(part[2:-1])
                chosen = inner.values.get("deserialize") or inner.values.get("serialize")
                if chosen is not None:
                    self.values[key] = chosen
                else:
                    self.flags.add(key)
            else:
                self.flags.add(key)


@dataclass
class Attrs:
    serde: Serde = field(default_factory=Serde)
    test_only: bool = False


def read_attrs(tokens: list[Token], i: int) -> tuple[Attrs, int]:
    attrs = Attrs()
    while i < len(tokens) and tokens[i].text == "#":
        inner = i + 1
        if tokens[inner].text == "!":
            inner += 1
        close = matching(tokens, inner)
        body = tokens[inner + 1 : close]
        if body and body[0].text == "serde" and len(body) > 1 and body[1].text == "(":
            attrs.serde.merge(body[2:-1])
        if body and body[0].text == "cfg":
            words = {t.text for t in body}
            if "test" in words and "not" not in words:
                attrs.test_only = True
        i = close + 1
    return attrs, i



@dataclass
class Field:
    name: str
    ty: list[Token]
    serde: Serde


@dataclass
class Variant:
    name: str
    shape: str  # unit, tuple, struct
    fields: list[Field]
    types: list[list[Token]]
    serde: Serde


@dataclass
class Item:
    name: str
    kind: str  # struct, enum, alias
    path: str
    serde: Serde
    params: list[str]
    shape: str = "struct"  # struct, tuple, unit (structs)
    fields: list[Field] = field(default_factory=list)
    types: list[list[Token]] = field(default_factory=list)
    variants: list[Variant] = field(default_factory=list)
    target: list[Token] = field(default_factory=list)


def generic_params(tokens: list[Token], i: int) -> tuple[list[str], int]:
    """The type parameters of `<...>` at `i`, and the index after it."""
    if i >= len(tokens) or tokens[i].text != "<":
        return [], i
    depth, j = 0, i
    while j < len(tokens):
        if tokens[j].text == "<":
            depth += 1
        elif tokens[j].text == ">":
            depth -= 1
            if depth == 0:
                break
        j += 1
    params = []
    for part in split_top(tokens[i + 1 : j]):
        if part[0].kind == "ident" and part[0].text != "const":
            params.append(part[0].text)
    return params, j + 1


def read_fields(tokens: list[Token]) -> list[Field]:
    fields = []
    for part in split_top(tokens):
        attrs, k = read_attrs(part, 0)
        if part[k].text == "pub":
            k += 1
            if k < len(part) and part[k].text == "(":
                k = matching(part, k) + 1
        name = part[k].text
        fields.append(Field(name, part[k + 2 :], attrs.serde))
    return fields


def read_types(tokens: list[Token]) -> list[list[Token]]:
    types = []
    for part in split_top(tokens):
        _, k = read_attrs(part, 0)
        if part[k].text == "pub":
            k += 1
            if k < len(part) and part[k].text == "(":
                k = matching(part, k) + 1
        types.append(part[k:])
    return types


def skip_to_body(tokens: list[Token], i: int) -> int:
    """Past a `where` clause, to the body's `{`, `(` or `;`."""
    while tokens[i].text not in ("{", "(", ";"):
        if tokens[i].text == "<":
            _, i = generic_params(tokens, i)
            continue
        i += 1
    return i


def read_items(tokens: list[Token], path: str, items: list[Item], start: int = 0, end: int | None = None) -> None:
    i = start
    end = len(tokens) if end is None else end
    while i < end:
        attrs, i = read_attrs(tokens, i)
        if i >= end:
            break
        if tokens[i].text == "pub":
            i += 1
            if tokens[i].text == "(":
                i = matching(tokens, i) + 1
        word = tokens[i].text
        if word in ("struct", "enum", "union") and tokens[i + 1].kind == "ident":
            name = tokens[i + 1].text
            params, j = generic_params(tokens, i + 2)
            j = skip_to_body(tokens, j)
            item = Item(name, "enum" if word == "enum" else "struct", path, attrs.serde, params)
            if tokens[j].text == ";":
                item.shape = "unit"
                after = j + 1
            else:
                close = matching(tokens, j)
                body = tokens[j + 1 : close]
                if word == "enum":
                    item.variants = read_variants(body)
                elif tokens[j].text == "(":
                    item.shape = "tuple"
                    item.types = read_types(body)
                else:
                    item.fields = read_fields(body)
                after = close + 1
                if tokens[j].text == "(":
                    after = skip_to_body(tokens, after)
                    after += 1 if tokens[after].text == ";" else 0
            if not attrs.test_only:
                items.append(item)
            i = after
            continue
        if word == "type" and tokens[i + 1].kind == "ident":
            name = tokens[i + 1].text
            params, j = generic_params(tokens, i + 2)
            semi = j
            while tokens[semi].text != ";":
                semi += 1
            if not attrs.test_only and tokens[j].text == "=":
                items.append(Item(name, "alias", path, attrs.serde, params, target=tokens[j + 1 : semi]))
            i = semi + 1
            continue
        if word == "mod" and tokens[i + 2].text == "{":
            close = matching(tokens, i + 2)
            if not attrs.test_only:
                read_items(tokens, path, items, i + 3, close)
            i = close + 1
            continue
        # Anything else: to its `;` or the end of its block. A `const fn`
        # is a function, whose body ends it.
        if word == "const" and i + 1 < end and tokens[i + 1].text in ("fn", "unsafe", "async", "extern"):
            word = "fn"
        while i < end:
            t = tokens[i]
            if t.kind == "punct" and t.text in OPEN:
                close = matching(tokens, i)
                if t.text == "{" and word not in ("const", "static", "let"):
                    i = close + 1
                    break
                i = close + 1
                continue
            i += 1
            if t.text == ";":
                break


def read_variants(tokens: list[Token]) -> list[Variant]:
    variants = []
    for part in split_top(tokens):
        attrs, k = read_attrs(part, 0)
        if k >= len(part):
            continue
        name = part[k].text
        rest = part[k + 1 :]
        if rest and rest[0].text == "{":
            close = matching(rest, 0)
            variants.append(Variant(name, "struct", read_fields(rest[1:close]), [], attrs.serde))
        elif rest and rest[0].text == "(":
            close = matching(rest, 0)
            variants.append(Variant(name, "tuple", [], read_types(rest[1:close]), attrs.serde))
        else:
            variants.append(Variant(name, "unit", [], [], attrs.serde))
    return variants



def renamed(name: str, rule: str | None, variant: bool = False) -> str:
    """`name` under serde's `rename_all` `rule`, exactly as serde_derive
    applies it: a variant's name is PascalCase, a field's snake_case."""
    if not rule:
        return name
    if variant:
        if rule == "lowercase":
            return name.lower()
        if rule == "UPPERCASE":
            return name.upper()
        if rule == "PascalCase":
            return name
        if rule == "camelCase":
            return name[:1].lower() + name[1:]
        snake = "".join(
            ("_" if i and c.isupper() else "") + c.lower() for i, c in enumerate(name)
        )
        if rule == "snake_case":
            return snake
        if rule == "SCREAMING_SNAKE_CASE":
            return snake.upper()
        if rule == "kebab-case":
            return snake.replace("_", "-")
        if rule == "SCREAMING-KEBAB-CASE":
            return snake.upper().replace("_", "-")
    else:
        if rule in ("lowercase", "snake_case"):
            return name
        if rule in ("UPPERCASE", "SCREAMING_SNAKE_CASE"):
            return name.upper()
        if rule in ("PascalCase", "camelCase"):
            pascal = "".join(part[:1].upper() + part[1:] for part in name.split("_"))
            return pascal if rule == "PascalCase" else pascal[:1].lower() + pascal[1:]
        if rule == "kebab-case":
            return name.replace("_", "-")
        if rule == "SCREAMING-KEBAB-CASE":
            return name.upper().replace("_", "-")
    raise InterfaceError(f"unknown rename_all rule {rule!r}")



def type_text(tokens: list[Token]) -> str:
    """A type as one string: paths shortened to their last segment,
    lifetimes dropped."""
    out: list[str] = []
    i = 0
    while i < len(tokens):
        t = tokens[i]
        if t.kind == "lifetime":
            i += 2 if i + 1 < len(tokens) and tokens[i + 1].text == "," else 1
            continue
        if t.kind == "ident" and i + 1 < len(tokens) and tokens[i + 1].text == "::":
            i += 2
            continue
        if t.text == "::":
            i += 1
            continue
        out.append(t.text)
        i += 1
    text = ""
    for piece in out:
        if text and (text[-1].isalnum() or text[-1] == "_") and (piece[0].isalnum() or piece[0] == "_"):
            text += " "
        text += piece
        if piece == ",":
            text += " "
        if piece == ";":
            text += " "
    return text.replace("<>", "")


def module_paths(tokens: list[Token]) -> dict[str, str]:
    """The module path a type is named by, as a file path under its crate's `src`
    (`remote/asked` for `crate::remote::asked::Shown`), for each type named by one."""
    paths: dict[str, str] = {}
    for i, t in enumerate(tokens):
        if t.kind != "ident" or (i + 1 < len(tokens) and tokens[i + 1].text == "::"):
            continue
        segments: list[str] = []
        j = i
        while j >= 2 and tokens[j - 1].text == "::" and tokens[j - 2].kind == "ident":
            segments.insert(0, tokens[j - 2].text)
            j -= 2
        segments = [s for s in segments if s not in ("crate", "self", "super")]
        if segments and segments[0].startswith("tilo_"):
            segments = segments[1:]
        if segments:
            paths[t.text] = "/".join(segments)
    return paths


def named_types(tokens: list[Token]) -> list[str]:
    names = []
    for i, t in enumerate(tokens):
        if t.kind != "ident":
            continue
        if i + 1 < len(tokens) and tokens[i + 1].text == "::":
            continue
        if t.text in ("dyn", "impl", "mut", "const", "as", "where", "for"):
            continue
        names.append(t.text)
    return names


@dataclass
class Spec:
    name: str
    version: int
    version_const: str
    encoding: str
    sources: list[str]
    roots: list[str]
    opaque: dict[str, str]
    serves: bool
    path: Path
    # The constant of the oldest version the image still serves of this
    # interface, when it serves a range rather than one version: an app built
    # against any version from it to `version_const` runs
    # (docs/architecture/compatibility.md).
    oldest_const: str = ""
    # Roots this interface carries as JSON although `encoding` is a compact format: one
    # socket can carry two protocols (Settings' language packs and the shell's tools
    # speak length-prefixed JSON beside the postcard calls). The compatibility check
    # judges them by the interface's encoding like every other root, and a check of what
    # a compact encoding allows reads this to leave them out.
    json_roots: list[str] = field(default_factory=list)
    # Constant lists of strings both sides hold alike though no type carries them,
    # each `file:CONST`: written into the schema a line a word.
    words: list[str] = field(default_factory=list)
    # The file whose `imports! { ... }` table is the wasm imports the host offers:
    # written into the schema like a word list, a line an import and its signature.
    imports: str = ""
    # A `with` module that writes a field as another type than the field holds, by its
    # path (a module under it counts as it): `{ replaces = "Held", by = "Carried" }`. The
    # schema records the field as carrying `Carried`, and follows that type, since its
    # bytes are what goes on the wire.
    written_as: dict[str, tuple[str, str]] = field(default_factory=dict)


def load_spec(path: Path) -> tuple[Spec, dict[str, str]]:
    data = tomllib.loads(path.read_text())
    spec = Spec(
        name=data["name"],
        version=int(data["version"]),
        version_const=data["version_const"],
        encoding=data.get("encoding", "json"),
        sources=list(data.get("sources", [])),
        roots=list(data.get("roots", [])),
        opaque=dict(data.get("opaque", {})),
        serves=bool(data.get("served_to_apps", False)),
        path=path,
        oldest_const=data.get("oldest_const", ""),
        json_roots=list(data.get("json_roots", [])),
        words=list(data.get("words", [])),
        imports=str(data.get("imports", "")),
        written_as={
            module: (str(entry["replaces"]), str(entry["by"]))
            for module, entry in data.get("written_as", {}).items()
        },
    )
    if spec.encoding not in ENCODINGS:
        raise InterfaceError(f"{path}: encoding must be one of {', '.join(ENCODINGS)}")
    if not isinstance(data.get("imports", ""), str):
        raise InterfaceError(f"{path}: `imports` names one file, not a list")
    # A file listed twice would read every type it defines twice, and the schema
    # would blame the code for defining it more than once.
    for listed in ("sources", "roots", "json_roots", "words"):
        names = getattr(spec, listed)
        twice = sorted({name for name in names if names.count(name) > 1})
        if twice:
            raise InterfaceError(f"`{listed}` lists {', '.join(twice)} more than once")
    stray = sorted(set(spec.json_roots) - set(spec.roots))
    if stray:
        raise InterfaceError(
            f"{path}: `json_roots` names {', '.join(stray)}, which `roots` does not: a "
            "root is carried as JSON only by saying so where the roots are"
        )
    return spec, dict(data.get("schema", {}))


def code_version(spec: Spec, root: Path = ROOT) -> int:
    return code_const(spec.version_const, root)


def code_const(reference: str, root: Path = ROOT) -> int:
    file, _, const = reference.partition(":")
    text = (root / file).read_text()
    found = re.search(rf"\bconst\s+{re.escape(const)}\s*:\s*\w+\s*=\s*([0-9_]+)\s*;", text)
    if not found:
        raise InterfaceError(f"{file} declares no `const {const}` with a number")
    return int(found.group(1).replace("_", ""))


def written_by_hand(serde: Serde) -> bool:
    """Whether a field's bytes go through a module of its own both ways.

    `with` hands over both directions; `serialize_with` or `deserialize_with`
    alone hands over one, and the other still reads or writes the field's type
    by position, so that type stays followed. What a `with` module writes is its
    own business (the runs of a claim, say), as a type with an impl of its own
    is."""
    return "with" in serde.values or (
        "serialize_with" in serde.values and "deserialize_with" in serde.values
    )


def rust_schema(
    spec: Spec, root: Path = ROOT, follow_written_by_hand: bool = True
) -> dict[str, str]:
    """The wire form of what `spec` carries, one line per item, field and variant.

    With `follow_written_by_hand` false, the types a field handed over both ways
    to a module (`written_by_hand`) names are not followed: whoever writes that
    field decides its bytes."""
    items: dict[str, list[Item]] = {}
    for source in spec.sources:
        found: list[Item] = []
        try:
            text = (root / source).read_text()
        except OSError as error:
            # A source the tree no longer holds is a declaration that does not
            # read: `carried_types` leaves that wire out by `InterfaceError`.
            raise InterfaceError(f"{source}: {error.strerror}") from error
        read_items(tokenize(text), source, found)
        for item in found:
            items.setdefault(item.name, []).append(item)
    schema: dict[str, str] = {}
    seen: set[str] = set()
    # A root named by two sources is written `path:Name`, as `version_const` is.
    pending = [
        (name, path or None) for path, _, name in (root.rpartition(":") for root in spec.roots)
    ]
    missing: dict[str, str] = {}
    ordered = spec.encoding == "postcard"

    def want(tokens: list[Token], params: list[str], at: str, from_path: str) -> None:
        modules = module_paths(tokens)
        for name in named_types(tokens):
            if name in params or name in STANDARD or name in spec.opaque:
                continue
            if name in items:
                # A type named by its module path (`crate::remote::asked::Shown`) is the one
                # that module's file defines, whichever other file defines one of that name.
                segments = modules[name].split("/") if name in modules else []
                at_path = next(
                    (
                        c.path
                        for k in range(len(segments))
                        for c in items[name]
                        if c.path.endswith(f"/{'/'.join(segments[k:])}.rs")
                    ),
                    from_path,
                )
                pending.append((name, at_path))
            elif name[:1].isupper():
                missing.setdefault(name, at)

    def listed(path: str) -> int:
        return spec.sources.index(path) if path in spec.sources else len(spec.sources)

    def resolve(name: str, from_path: str | None) -> Item:
        """The type `name` names where `from_path` names it: the one that file defines, else
        the one its own crate defines, else the one the earliest listed source defines (a
        crate names another's type by the dependency the sources list it from)."""
        candidates = items[name]
        if len(candidates) > 1:
            local = [c for c in candidates if c.path == from_path]
            if len(local) == 1:
                return local[0]
            if from_path is None:
                places = ", ".join(sorted({c.path for c in candidates}))
                raise InterfaceError(f"`{name}` is defined more than once ({places})")
            crate = from_path.split("/src/")[0] + "/src/"
            own = [c for c in candidates if c.path.startswith(crate)]
            if len(own) == 1:
                return own[0]
            return min(candidates, key=lambda c: listed(c.path))
        return candidates[0]

    def field_line(
        f: Field, index: int, rule: str | None, item: Item, owner: str
    ) -> tuple[str, str] | None:
        params, path = item.params, item.path
        defaulted = "default" in item.serde.flags or "default" in item.serde.values
        if "skip" in f.serde.flags or "skip_deserializing" in f.serde.flags:
            return None
        wire = f.serde.values.get("rename", renamed(f.name, rule))
        carried = written_as(f.serde)
        tokens = f.ty
        if carried:
            held, by = carried
            tokens = tokenize(re.sub(rf"\b{re.escape(held)}\b", by, type_text(f.ty)))
        ty = type_text(tokens)
        notes = []
        if ordered:
            notes.append(f"#{index}")
        notes.append(ty)
        optional = defaulted or "default" in f.serde.flags or "default" in f.serde.values
        if not ordered and (optional or ty.startswith("Option<")):
            notes.append("optional")
        if "flatten" in f.serde.flags:
            notes.append("flatten")
        for key in ("with", "deserialize_with"):
            if key in f.serde.values:
                notes.append(f"{key}={f.serde.values[key]}")
        if carried or follow_written_by_hand or not written_by_hand(f.serde):
            want(tokens, params, f"{owner}.{wire}", path)
        return f"{owner}.{wire}", " ".join(notes)

    def written_as(serde: Serde) -> tuple[str, str] | None:
        module = serde.values.get("with", "")
        for prefix, carried in spec.written_as.items():
            if module == prefix or module.startswith(f"{prefix}::"):
                return carried
        return None

    # Every type reached, by its name: two types of one name are both recorded, the
    # one of the earliest listed source under its name and the other with its file
    # (`Name@path`), so neither hides the other.
    reached: dict[str, set[str]] = {}

    def schema_name(name: str, path: str) -> str:
        reached.setdefault(name, set()).add(path)
        return f"{name}@{path}"

    while pending:
        name, from_path = pending.pop(0)
        if name not in items:
            if name not in seen:
                seen.add(name)
                missing.setdefault(name, "roots")
            continue
        item = resolve(name, from_path)
        name = schema_name(name, item.path)
        if name in seen:
            continue
        seen.add(name)
        serde = item.serde
        container = []
        for key in ("tag", "content", "from", "try_from", "into"):
            if key in serde.values:
                container.append(f"{key}={serde.values[key]}")
                if key in ("from", "try_from"):
                    want(tokenize(serde.values[key]), item.params, name, item.path)
        for flag in ("untagged", "transparent", "deny_unknown_fields"):
            if flag in serde.flags:
                container.append(flag)
        if item.kind == "alias":
            schema[name] = f"alias {type_text(item.target)}"
            want(item.target, item.params, name, item.path)
            continue
        if item.kind == "struct":
            if item.shape == "unit":
                schema[name] = " ".join(["unit", *container])
                continue
            if item.shape == "tuple":
                inner = ", ".join(type_text(t) for t in item.types)
                schema[name] = " ".join([f"tuple({inner})", *container])
                if follow_written_by_hand or not written_by_hand(serde):
                    for t in item.types:
                        want(t, item.params, name, item.path)
                continue
            schema[name] = " ".join(["struct", *container])
            rule = serde.values.get("rename_all")
            for index, f in enumerate(item.fields):
                line = field_line(f, index, rule, item, name)
                if line:
                    schema[line[0]] = line[1]
            continue
        style = "external"
        if "untagged" in serde.flags:
            style = "untagged"
        elif "tag" in serde.values:
            style = "internal"
        schema[name] = " ".join(["enum", style, *[c for c in container if c != "untagged"]])
        rule = serde.values.get("rename_all")
        field_rule = serde.values.get("rename_all_fields")
        index = 0
        for variant in item.variants:
            if "skip" in variant.serde.flags or "skip_deserializing" in variant.serde.flags:
                continue
            wire = variant.serde.values.get("rename", renamed(variant.name, rule, variant=True))
            owner = f"{name}::{wire}"
            notes = [f"#{index}"] if ordered else []
            index += 1
            if variant.shape == "unit":
                notes.append("unit")
            elif variant.shape == "tuple":
                notes.append(f"tuple({', '.join(type_text(t) for t in variant.types)})")
                if follow_written_by_hand or not written_by_hand(variant.serde):
                    for t in variant.types:
                        want(t, item.params, owner, item.path)
            else:
                notes.append("struct")
            if "other" in variant.serde.flags:
                notes.append("other")
            for key in ("with", "deserialize_with"):
                if key in variant.serde.values:
                    notes.append(f"{key}={variant.serde.values[key]}")
            schema[owner] = " ".join(notes)
            vrule = variant.serde.values.get("rename_all", field_rule)
            for findex, f in enumerate(variant.fields):
                line = field_line(f, findex, vrule, item, owner)
                if line:
                    schema[line[0]] = line[1]
    plain = {f"{name}@{min(paths, key=listed)}": name for name, paths in reached.items()}

    def written(key: str) -> str:
        at = key.find("@")
        if at < 0:
            return key
        end = key.find(".rs", at) + len(".rs")
        head = key[:end]
        return plain[head] + key[end:] if head in plain else key

    schema = {written(key): value for key, value in schema.items()}
    if missing:
        listed = ", ".join(f"`{name}` (in {at})" for name, at in sorted(missing.items()))
        raise InterfaceError(
            f"{spec.path.relative_to(root) if spec.path.is_relative_to(root) else spec.path}: "
            f"types the sources do not define: {listed}; add the file that defines each to "
            "`sources`, or list it under [opaque] with what it is"
        )
    return schema



def word_list(entry: str, root: Path = ROOT) -> tuple[str, list[str]]:
    """A constant list of strings in the code, named `file:CONST` as
    `version_const` is: its name and its words."""
    file, _, const = entry.partition(":")
    text = (root / file).read_text()
    found = re.search(
        rf"\bconst\s+{re.escape(const)}\s*:\s*&\s*\[\s*&\s*str\s*\]\s*=\s*&\s*\[(.*?)\]\s*;",
        text,
        re.S,
    )
    if not found:
        raise InterfaceError(f"{file} declares no `const {const}: &[&str]`")
    body = re.sub(r"//[^\n]*", "", found.group(1))
    words = re.findall(r'"((?:[^"\\]|\\.)*)"', body)
    if not words:
        raise InterfaceError(f"{file}: `const {const}` lists no word")
    return const, words


def imports_of(spec: Spec, root: Path = ROOT) -> dict[str, str]:
    """The wasm imports the host's `imports! { ... }` table holds, each with the
    parameters and result it passes (`i` i32, `l` i64, `f` f64), by import name."""
    if not spec.imports:
        return {}
    text = (root / spec.imports).read_text()
    opened = re.search(r"(?m)^imports!\s*\{", text)
    if not opened:
        raise InterfaceError(f"{spec.imports} declares no `imports! {{ ... }}` table")
    close = text.find("\n}", opened.end())
    if close < 0:
        raise InterfaceError(f"{spec.imports}: its `imports!` table does not close")
    rows = re.findall(
        r'\(\s*[A-Za-z_][A-Za-z0-9_]*\s*,\s*"([^"]+)"\s*,\s*"([^"]*)"\s*,\s*"([^"]*)"\s*\)',
        text[opened.end() : close],
    )
    if not rows:
        raise InterfaceError(f"{spec.imports}: its `imports!` table lists no import")
    imports: dict[str, str] = {}
    for name, params, result in rows:
        if name in imports:
            raise InterfaceError(f"{spec.imports}: `imports!` lists `{name}` more than once")
        imports[name] = f"{params} -> {result}"
    return imports


def schema_of(spec: Spec, root: Path = ROOT) -> dict[str, str]:
    schema = rust_schema(spec, root) if spec.roots else {}
    # A word list is written like an enum, a line for the list and one for each
    # word, so a word added or gone is judged as a message added or gone is.
    for entry in spec.words:
        const, words = word_list(entry, root)
        schema[const] = "words"
        for word in words:
            schema[f"{const}::{word}"] = "word"
    # The host's import table is written the same way: a line for the table and
    # one for each import, its signature beside it. Both sides hold it alike, and
    # a side that does not know an import, or reads its parameters otherwise,
    # cannot link the other.
    if spec.imports:
        schema["IMPORTS"] = "imports"
        for name, signature in imports_of(spec, root).items():
            schema[f"IMPORTS::{name}"] = signature
    return dict(sorted(schema.items()))



def owner_of(key: str) -> str:
    """The type a schema line belongs to."""
    head = key.split(".", 1)[0]
    return head.split("::", 1)[0]


def top_type(key: str) -> str:
    return key.split(".", 1)[0].split("::", 1)[0]


def field_spot(key: str, value: str) -> tuple[str, str] | None:
    """Where a postcard field sits: its parent and the position-plus-type the
    wire carries for it, or `None` when the line is not a field."""
    if "." not in key or not value.startswith("#"):
        return None
    return key.rsplit(".", 1)[0], value


def renamed_fields(before: dict[str, str], now: dict[str, str]) -> tuple[set[str], set[str]]:
    """The `(gone, new)` field names that are one field under another name.

    A postcard field's name never reaches the wire: only its position and type
    do. So a field that is gone from `before` is compatible with a new field
    of the same type at the same position in `now` — a rename. A type that
    moves to another position, or changes type, is not."""
    gone = {key for key in before if key not in now}
    added = {key for key in now if key not in before}
    moved_away: set[str] = set()
    moved_in: set[str] = set()
    for key in sorted(gone):
        spot = field_spot(key, before[key])
        if spot is None:
            continue
        for other in sorted(added - moved_in):
            if field_spot(other, now[other]) == spot:
                moved_away.add(key)
                moved_in.add(other)
                break
    return moved_away, moved_in


def incompatible(before: dict[str, str], now: dict[str, str], encoding: str) -> list[str]:
    """Why `now` cannot talk to `before`, one reason per line; empty when it
    can."""
    reasons = []
    old_types = {top_type(key) for key in before}
    renamed_away, renamed_in = renamed_fields(before, now) if encoding == "postcard" else (set(), set())
    for key, value in before.items():
        if key in renamed_in or key in renamed_away:
            continue
        if key not in now:
            reasons.append(f"`{key}` is gone")
        elif now[key] != value:
            reasons.append(f"`{key}` is now `{now[key]}`, was `{value}`")
    for key, value in now.items():
        if key in before or key in renamed_in:
            continue
        if top_type(key) not in old_types:
            continue  # a new type: judged where it is used
        parent = key.rsplit(".", 1)[0] if "." in key else None
        added_field = parent is not None and parent in before
        if (
            encoding == "json"
            and added_field
            and "optional" in value.split()
            and "deny_unknown_fields" not in before.get(owner_of(key), "")
        ):
            continue
        reasons.append(f"`{key}` is new ({value})")
    return reasons



def interface_files(root: Path = ROOT) -> list[Path]:
    """Every committed interface: one per owning crate, at its root."""
    return sorted([*root.glob(f"crates/*/*/{FILE}"), *root.glob(f"tools/*/{FILE}")])


def toml_string(value: str) -> str:
    return '"' + value.replace("\\", "\\\\").replace('"', '\\"') + '"'


def render(spec: Spec, schema: dict[str, str], authored: str) -> str:
    """The file: the authored header with `version` rewritten, then the
    schema."""
    head = re.sub(r"(?m)^version\s*=.*$", f"version = {spec.version}", authored, count=1)
    lines = [head.rstrip() + "\n", "\n[schema]\n"]
    for key, value in schema.items():
        lines.append(f"{toml_string(key)} = {toml_string(value)}\n")
    return "".join(lines)


def authored_part(text: str) -> str:
    before, _, _ = text.partition("\n[schema]")
    if not before.startswith(HEADER):
        before = HEADER + before.lstrip()
    return before


def served_versions(root: Path = ROOT) -> dict[str, int]:
    data = tomllib.loads((root / SYSTEM_INTERFACES).read_text())
    return dict(data.get("interfaces", {}))


def runtime_oldest(root: Path = ROOT, current: int = 0) -> int:
    """The oldest runtime interface version the image still serves: `[runtime]
    oldest`, or the current one when it serves only that."""
    data = tomllib.loads((root / SYSTEM_INTERFACES).read_text())
    return int(data.get("runtime", {}).get("oldest", current))


def check(root: Path = ROOT) -> list[str]:
    problems = []
    served = served_versions(root)
    files = interface_files(root)
    if not files:
        problems.append(f"crates/: no {FILE} is committed under crates/*/*/")
    for path in files:
        rel = path.relative_to(root)
        try:
            spec, committed = load_spec(path)
            declared = code_version(spec, root)
            oldest = code_const(spec.oldest_const, root) if spec.oldest_const else declared
            schema = schema_of(spec, root)
        except (InterfaceError, KeyError, OSError, tomllib.TOMLDecodeError) as error:
            problems.append(f"{rel}: {error}")
            continue
        if declared != spec.version:
            problems.append(
                f"{rel}: records version {spec.version}, the code declares {declared} "
                f"({spec.version_const}); run `python3 tools/policy/check_interfaces.py write`"
            )
        if not 1 <= oldest <= declared:
            problems.append(
                f"{rel}: declares oldest version {oldest} ({spec.oldest_const}), not one of "
                f"the versions it serves (1 to {declared})"
            )
        elif spec.oldest_const:
            declared_oldest = runtime_oldest(root, declared)
            if declared_oldest != oldest:
                problems.append(
                    f"{SYSTEM_INTERFACES}: serves {spec.name} from {declared_oldest} "
                    f"(`[runtime] oldest`), the code declares {oldest} ({spec.oldest_const})"
                )
        if schema != committed:
            changed = sorted(set(schema.items()) ^ set(committed.items()))
            sample = ", ".join(f"`{key}`" for key, _ in changed[:5])
            problems.append(
                f"{rel}: the code's {spec.name} interface differs from the committed schema "
                f"({sample}{', ...' if len(changed) > 5 else ''}); review it and run "
                "`python3 tools/policy/check_interfaces.py write`"
            )
        if spec.serves and served.get(spec.name) != declared:
            problems.append(
                f"{SYSTEM_INTERFACES}: serves {spec.name} = {served.get(spec.name)}, "
                f"the code declares {declared}"
            )
        if spec.name == "package":
            problems.extend(env_runtime_format(declared, root))
    problems.extend(app_service_versions(root))
    problems.extend(process_link_served(root))
    return problems


# The first runtime interface version whose apps speak the device's process link at its current
# version: an app runs on the tilolang runtime it was built with, whose process is the link's
# other side, so the image serves no runtime interface version before it.
PROCESS_LINK_SINCE = "crates/core/runtime-portal/src/packet.rs:SPOKEN_SINCE_RUNTIME_INTERFACE"


def process_link_served(root: Path = ROOT) -> list[str]:
    """Whether the oldest runtime interface version served is one whose apps speak the process
    link at its current version."""
    try:
        since = code_const(PROCESS_LINK_SINCE, root)
    except (InterfaceError, OSError) as error:
        return [str(error)]
    oldest = runtime_oldest(root, 0)
    if oldest < since:
        return [
            f"{SYSTEM_INTERFACES}: serves the runtime interface from {oldest}, but apps built "
            f"before {since} speak an older process link than this daemon "
            f"({PROCESS_LINK_SINCE}): raise `[runtime] oldest` and "
            "OLDEST_RUNTIME_INTERFACE_VERSION to it"
        ]
    return []


def service_versions(root: Path = ROOT) -> dict[str, tuple[int, int]]:
    """The versions this system serves each app-facing service at, oldest and
    current: ``shell-ui`` and ``messaging`` their own one, and each runtime
    service the runtime interface's range."""
    data = tomllib.loads((root / SYSTEM_INTERFACES).read_text())
    interfaces = data.get("interfaces", {})
    versions = {}
    if "runtime" in interfaces and data.get("runtime", {}).get("services"):
        current = interfaces["runtime"]
        oldest = runtime_oldest(root, current)
        versions = {
            service: (min(oldest, current), current)
            for service in data["runtime"]["services"]
        }
    for name in ("shell-ui", "messaging"):
        if name in interfaces:
            versions[name] = (interfaces[name], interfaces[name])
    return versions


def app_service_versions(root: Path = ROOT) -> list[str]:
    """Every committed app manifest asks for each service at a version the
    system serves: an app runs only where every service it names is, so one
    asking for any other is refused at install on the system built beside it.
    A runtime service is served at every version from the image's oldest to its
    current one; the others at one version."""
    served = service_versions(root)
    problems = []
    manifests = list(root.glob("apps/**/tilo-app.toml"))
    for manifest in sorted(manifests):
        if "target" in manifest.parts:
            continue
        try:
            services = tomllib.loads(manifest.read_text()).get("sandbox", {}).get("services", {})
        except tomllib.TOMLDecodeError as error:
            problems.append(f"{manifest.relative_to(root)}: {error}")
            continue
        for name, requirement in services.items():
            _, _, version = str(requirement).rpartition("@")
            if name not in served or not version.isdigit():
                continue
            oldest, current = served[name]
            if oldest <= int(version) <= current:
                continue
            serves = f"{oldest} to {current}" if oldest < current else str(current)
            problems.append(
                f"{manifest.relative_to(root)}: asks for {name} {requirement}, "
                f"{SYSTEM_INTERFACES} serves {name} {serves}"
            )
    return problems


# The published env-runtime is a package; its definition's bytes are its
# fingerprint, so declaring the format there makes a new format a new runtime.
ENV_RUNTIME = "os/Containerfile.env-runtime"


def env_runtime_format(declared: int, root: Path = ROOT) -> list[str]:
    text = (root / ENV_RUNTIME).read_text()
    found = re.findall(r"(?m)^# package-format: (\d+)$", text)
    if found != [str(declared)]:
        return [
            f"{ENV_RUNTIME}: declares package-format {', '.join(found) or 'none'}, the code's "
            f"package format is {declared}; a runtime of another format does not install, "
            "so declare it there (a new runtime is published from it)"
        ]
    return []


def write(root: Path = ROOT) -> list[str]:
    problems = []
    for path in interface_files(root):
        try:
            spec, _ = load_spec(path)
            spec.version = code_version(spec, root)
            schema = schema_of(spec, root)
        except (InterfaceError, KeyError, OSError) as error:
            problems.append(f"{path.relative_to(root)}: {error}")
            continue
        path.write_text(render(spec, schema, authored_part(path.read_text())))
    return problems


def at_revision(root: Path, revision: str, rel: str) -> str | None:
    """`rel` as `revision` has it; `None` where it has no such file."""
    shown = subprocess.run(
        ["git", "show", f"{revision}:{rel}"],
        cwd=root,
        capture_output=True,
    )
    return shown.stdout.decode() if shown.returncode == 0 else None


def defined_types(sources: list[str], root: Path) -> set[str]:
    """The type names the `sources` `root` holds define."""
    names: set[str] = set()
    for source in sources:
        items: list[Item] = []
        read_items(tokenize((root / source).read_text()), source, items)
        names.update(item.name for item in items)
    return names


def schema_at(revision: str, rel: str, root: Path = ROOT) -> tuple[dict, int, dict[str, str]] | None:
    """The interface `rel` names as `revision` has it: its file, its version
    and its schema, read from that revision's sources by this extractor, so
    a change to how the schema is written is never mistaken for a change to
    the interface. `None` when the revision has no such file."""
    text = at_revision(root, revision, rel)
    if text is None:
        return None
    data = tomllib.loads(text)
    import tempfile

    with tempfile.TemporaryDirectory() as scratch:
        scratch_root = Path(scratch)
        target = scratch_root / rel
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text)
        try:
            spec, committed = load_spec(target)
            wanted = {
                *spec.sources,
                spec.version_const.partition(":")[0],
                *(entry.partition(":")[0] for entry in spec.words),
            }
            if spec.imports:
                wanted.add(spec.imports)
            for source in wanted:
                content = at_revision(root, revision, source)
                if content is None:
                    raise InterfaceError(f"{revision} has no {source}")
                path = scratch_root / source
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(content)
            # A root that revision's own code does not define declares no bytes: the
            # declaration is stale there, and `check` names it in the tree that holds
            # it. Dropping it here keeps a stale line out of what an interface is
            # compared with, so removing it is no incompatible change.
            defined = defined_types(spec.sources, scratch_root)
            spec.roots = [
                name for name in spec.roots if name in defined or name in spec.opaque
            ]
            return data, code_version(spec, scratch_root), schema_of(spec, scratch_root)
        except (InterfaceError, KeyError, OSError):
            # What that revision committed, when its sources no longer read.
            return data, int(data.get("version", 0)), dict(data.get("schema", {}))


def files_at(revision: str, root: Path = ROOT) -> dict[str, str]:
    """Interface name -> the path of its file at `revision`, wherever it was:
    an interface whose number moved to another crate is still compared."""
    listed = subprocess.run(
        ["git", "ls-tree", "-r", "--name-only", revision, "--", "crates", "tools"],
        cwd=root,
        capture_output=True,
        text=True,
    )
    found = {}
    for rel in listed.stdout.splitlines():
        depth = 2 if rel.startswith("tools/") else 3
        if rel.count("/") != depth or not rel.endswith(f"/{FILE}"):
            continue
        text = at_revision(root, revision, rel)
        if text is None:
            continue
        try:
            found[tomllib.loads(text)["name"]] = rel
        except (tomllib.TOMLDecodeError, KeyError):
            continue
    return found


def against(base: str, root: Path = ROOT) -> list[str]:
    problems = []
    before = files_at(base, root)
    # What each interface declares now, so a member that moved to another
    # interface (its own number, served on its own) is judged there, not
    # taken for one gone from the interface it left.
    now_schemas: dict[str, dict[str, str]] = {}
    for path in interface_files(root):
        try:
            spec, _ = load_spec(path)
            now_schemas[spec.name] = schema_of(spec, root)
        except (InterfaceError, KeyError, OSError, tomllib.TOMLDecodeError):
            continue
    for path in interface_files(root):
        rel = path.relative_to(root).as_posix()
        try:
            name = load_spec(path)[0].name
        except (InterfaceError, KeyError, OSError, tomllib.TOMLDecodeError) as error:
            problems.append(f"{rel}: {error}")
            continue
        old = schema_at(base, before[name], root) if name in before else None
        if old is None:
            continue
        _, old_version, old_schema = old
        try:
            spec, _ = load_spec(path)
            version = code_version(spec, root)
            schema = schema_of(spec, root)
        except (InterfaceError, KeyError, OSError) as error:
            problems.append(f"{rel}: {error}")
            continue
        elsewhere = {
            key
            for other, other_schema in now_schemas.items()
            if other != spec.name
            for key in other_schema
        }
        old_schema = {
            key: value
            for key, value in old_schema.items()
            if key in schema or key not in elsewhere
        }
        reasons = incompatible(old_schema, schema, spec.encoding)
        if reasons and version <= old_version:
            shown = "; ".join(reasons[:8]) + ("; ..." if len(reasons) > 8 else "")
            problems.append(
                f"{rel}: the {spec.name} interface changed incompatibly ({shown}) without a new "
                f"version; bump {spec.version_const} past {old_version}, run "
                "`python3 tools/policy/check_interfaces.py write`, and update the other side"
            )
    return problems


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("check")
    sub.add_parser("write")
    base = sub.add_parser("against")
    base.add_argument("base")
    args = parser.parse_args(argv)
    if args.command == "check":
        problems = check()
        for problem in problems:
            print(problem)
        return 1 if problems else 0
    elif args.command == "write":
        problems = write()
    else:
        problems = against(args.base)
    for problem in problems:
        print(f"::error::{problem}", file=sys.stderr)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
