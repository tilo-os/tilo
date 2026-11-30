#!/usr/bin/env python3
"""Write one tilolang ids lock from two: the commit's and the working file's.

`app.ids` is an input to `tilolang check --write-ids`, not only its answer: a declaration's id
comes from the lock, and the catalogue of every locale is keyed by that id. A commit that stages
sources newer than the lock it stages would otherwise get fresh ids for declarations the person
already has ids for, and every translation staged under the old ids would name nothing. So the
copy the ids generator reads carries both locks' entries: the commit's, and the working file's
under the names the commit's lacks.

Usage: merge_ids_lock.py STAGED WORKING, printing the merged lock. A missing file is an empty
lock.
"""

import sys
from pathlib import Path

HEADER = "# tilolang ids: generated, commit it. Edit only through `tilolang ids --rename`."
RETIRED = "# retired"


def read(path):
    """The lock at `path` as (live entries, retired entries), each name to its id."""
    entries, retired = {}, {}
    section = entries
    try:
        text = Path(path).read_text(encoding="utf-8")
    except FileNotFoundError:
        return entries, retired
    for raw in text.splitlines():
        line = raw.strip()
        if not line:
            continue
        if line == RETIRED:
            section = retired
            continue
        if line.startswith("#"):
            continue
        name, separator, id = line.partition("=")
        name, id = name.strip(), id.strip()
        if not separator or not name or not id or any(character.isspace() for character in id):
            raise SystemExit(f"{path}: expected `name = id`, not {raw!r}")
        section.setdefault(name, id)
    return entries, retired


def main(argv):
    if len(argv) != 3:
        raise SystemExit("usage: merge_ids_lock.py STAGED WORKING")
    entries, retired = read(argv[1])
    working_entries, working_retired = read(argv[2])
    for name, id in working_entries.items():
        entries.setdefault(name, id)
    for name, id in working_retired.items():
        retired.setdefault(name, id)
    # A name the working lock still declares is live, whatever the staged lock retired it to, and
    # an id one of them holds is never also retired.
    for name in entries:
        retired.pop(name, None)
    live = set(entries.values())
    retired = {name: id for name, id in retired.items() if id not in live}
    lines = [HEADER, *[f"{name} = {id}" for name, id in sorted(entries.items())]]
    if retired:
        lines += ["", RETIRED, *[f"{name} = {id}" for name, id in sorted(retired.items())]]
    sys.stdout.write("\n".join(lines) + "\n")


if __name__ == "__main__":
    main(sys.argv)
