"""Exercise the reader in a newly created, disposable, isolated native workspace."""

import argparse
import json
import subprocess
import sys
import tempfile
from pathlib import Path
from uuid import UUID, uuid4

import transfer


def fixture(directory, details=False):
    directory.mkdir(mode=0o700)
    source = str(uuid4())
    collections = {
        "tasks": [{"title": "Maple", "done": False}, {"title": "Elm", "done": True}],
        "notes": [{"title": "Birch", "body": "Morning **dew**"},
                  {"title": "Pine", "body": "Café on the *hill*", "parent": 0}],
        "files": [{"path": f"{folder}/Oak.txt", "text": f"{folder} woodland 🍁\n"}
                  for folder in ("North", "South")],
    }
    if details:
        collections["notes"][1]["pinned"] = True
        collections["tasks"][1]["priority"] = "urgent"
    for kind, rows in collections.items():
        with (directory / kind).open("x", encoding="utf-8") as out:
            json.dump({"version": 1, "source": source, "kind": kind, "rows": rows}, out)


def check_source(workspace, directory, details):
    """Compare a reopened fictional source with both its archives and the expected content."""
    with tempfile.TemporaryDirectory() as scratch:
        expected = Path(scratch) / "expected"
        fixture(expected, details)
        for kind in ("tasks", "notes", "files"):
            output = Path(scratch) / kind
            subprocess.run([sys.executable, str(Path(transfer.__file__)), "export", kind,
                            str(workspace), str(output), "--native-source"], check=True)
            transfer.require(output.read_bytes() == (directory / kind).read_bytes(),
                             f"{kind} changed on reopen")
            rows = json.loads(output.read_bytes())["rows"]
            wanted = json.loads((expected / kind).read_bytes())["rows"]
            if kind == "files":
                rows.sort(key=lambda row: row["path"])
            transfer.require(rows == wanted, f"Unexpected {kind} content")


def check(workspace, directory, interrupt):
    for kind in ("tasks", "notes", "files"):
        archive = directory / kind
        rows = json.loads(archive.read_bytes())["rows"]
        transfer.require(len(rows) == 2, "Use the documented two-record fixture")
        command = [sys.executable, str(Path(transfer.__file__)), "import", kind,
                   str(workspace), str(archive), "--writers-paused", "--confirm-destination", str(workspace)]
        refused = subprocess.run(command[:-2], capture_output=True)
        transfer.require(refused.returncode and b"Confirm the exact destination" in refused.stderr,
                         "Missing confirmation was not refused")
        if interrupt:
            # Stop after the first durable product write, before its readback.
            invoke = transfer.cli

            def stop_after_write(*args, **kwargs):
                result = invoke(*args, **kwargs)
                if kwargs.get("calls"):
                    raise InterruptedError
                return result

            transfer.cli = stop_after_write
            try:
                saved = sys.argv
                sys.argv = command[1:]
                transfer.main()
            except InterruptedError:
                print(f"Interrupted {kind} after one write", flush=True)
            else:
                raise AssertionError("Expected a write in an empty workspace")
            finally:
                transfer.cli = invoke
                sys.argv = saved
        subprocess.run(command, check=True)
        with tempfile.TemporaryDirectory() as scratch:
            changed = json.loads(archive.read_bytes())
            changed["rows"][0]["text" if kind == "files" else "title"] = "Conflicting copy"
            conflict = Path(scratch) / "conflict"
            conflict.write_text(json.dumps(changed))
            refused = subprocess.run([*command[:5], str(conflict), *command[6:]],
                                     capture_output=True)
            transfer.require(refused.returncode and b"Destination" in refused.stderr,
                             "A conflicting import was not refused")
        if kind == "files":
            actual = transfer.export_files(workspace)
            transfer.require(sorted(actual, key=lambda f: f["path"]) == sorted(
                rows, key=lambda f: f["path"]), "Unexpected files")
        else:
            actual = transfer.records(workspace, "so.tilo." + kind,
                                      "items" if kind == "tasks" else "notes")
            if kind == "tasks":
                for item in actual:
                    item["priority"] = item["priority"]["variant"]
            transfer.require(len(actual) == 2 and all(
                row.items() <= item.items() for row, item in zip(rows, actual)
            ), "Unexpected records after conflict")
            field = "priority" if kind == "tasks" else "pinned"
            if field in rows[1]:
                with tempfile.TemporaryDirectory() as scratch:
                    legacy = json.loads(archive.read_bytes())
                    del legacy["rows"][1][field]
                    copy = Path(scratch) / "legacy"
                    copy.write_text(json.dumps(legacy))
                    refused = subprocess.run([*command[:5], str(copy), *command[6:]],
                                             capture_output=True)
                    transfer.require(refused.returncode and b"Destination" in refused.stderr,
                                     "Missing metadata should conflict with destination")
                    subprocess.run(command, check=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("workspace", type=UUID)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--interrupt", action="store_true")
    parser.add_argument("--details", action="store_true")
    parser.add_argument("--fixture", action="store_true")
    parser.add_argument("--check-source", action="store_true")
    args = parser.parse_args()
    if args.check_source:
        if args.fixture or args.interrupt:
            parser.error("--check-source reads an existing fixture only")
        check_source(args.workspace, args.directory, args.details)
        sys.exit(0)
    if args.fixture:
        fixture(args.directory, args.details)
    check(args.workspace, args.directory, args.interrupt)
