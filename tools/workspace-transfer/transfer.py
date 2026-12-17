"""Copy historical Notes, Tasks and text files through two separately authorized Tilo CLIs."""

import argparse
import json
import os
import subprocess
import sys
import unicodedata
from pathlib import Path
from uuid import UUID


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def cli(workspace, *args, calls=None):
    command = ["tilo", "--json", "-w", str(workspace), *args]
    result = subprocess.run(command, check=True, stdout=subprocess.PIPE,
                            input=json.dumps(calls).encode() if calls else None)
    return json.loads(result.stdout)


def parts(path):
    names = path.split("/")
    require(all(x and x.strip() == x and len(x.encode()) <= 255 and x not in (".", "..") and not x.startswith("-")
                and x == unicodedata.normalize("NFC", x) and x.isprintable()
                and not any(c in x for c in "\\\0\r\n") for x in names), "Unsafe path")
    return names


def entries(workspace, folder):
    args = ["folder=" + folder] if folder else []
    page = cli(workspace, "do", "files#list", *args)["result"]
    require(page["folder"] == folder and page["next"] is None
            and len(page["entries"]) == page["total"], "Incomplete folder listing")
    return page["entries"]


def read(workspace, path):
    result = cli(workspace, "do", "files#read-text", "file=" + path)["result"]
    require(result["file"] == path and result["from"] == 0 and result["next"] is None
            and len(result["text"].encode()) == result["size"], "Incomplete text file")
    return result["text"]


def export_files(workspace, folder="", unsupported=None):
    rows = []
    for entry in entries(workspace, folder):
        path = entry["path"]
        require(parts(path) == ([*parts(folder)] if folder else []) + [entry["name"]],
                "Unexpected file path")
        if entry["kind"] == "folder":
            children = export_files(workspace, path, unsupported)
            if unsupported is not None and not children:
                unsupported.append({"folder": path, "reason": "No readable files"})
                continue
            require(children, "Empty folder requires manual export")
            rows.extend(children)
        else:
            require(entry["kind"] == "file", "Unknown file type")
            try:
                text = read(workspace, path)
                require(len(text.encode()) == entry["size"], "File size changed")
            except (ValueError, subprocess.CalledProcessError):
                if unsupported is None:
                    raise
                unsupported.append({"file": path, "reason": "Incomplete or unreadable as text"})
                continue
            rows.append({"path": path, "text": text})
    return rows


def files_by_path(rows):
    names = {}
    folders = set()
    expected = {}
    for row in rows:
        require(set(row) == {"path", "text"} and isinstance(row["text"], str), "Invalid file")
        path = row["path"]
        components = parts(path)
        for end in range(1, len(components) + 1):
            prefix = "/".join(components[:end])
            require(names.setdefault(prefix.casefold(), prefix) == prefix, "Ambiguous path")
            if end < len(components):
                folders.add(prefix)
        require(path not in expected, "Duplicate path")
        expected[path] = row["text"]
    require(not folders.intersection(expected), "File also used as folder")
    return expected


def restore_files(workspace, rows):
    expected = files_by_path(rows)
    current = export_files(workspace)
    files_by_path(current)
    require(all(expected.get(row["path"]) == row["text"] for row in current),
            "Destination contains other files. Nothing replaced.")
    present = {row["path"] for row in current}
    for path, text in expected.items():
        if path in present:
            continue
        folder, _, name = path.rpartition("/")
        args = {"folder": folder, "name": name, "text": text, "replace": False}
        guidance = ("Destination creation unconfirmed. Check for conflicts and permissions, "
                    "then retry with a CLI and service supporting files#write-file "
                    "with replace=false. Do not use files put.")
        try:
            reply = cli(workspace, "do", "-", calls=[{"path": "files#write-file", "args": args}])
            step, = reply["steps"]
            result = step["result"]
            require(reply["status"] == step["status"] == "ok"
                    and step["path"] == "files#write-file" and result["path"] == path
                    and result["replaced"] is False, guidance)
        except (subprocess.CalledProcessError, KeyError, TypeError, ValueError) as error:
            raise ValueError(guidance) from error
        require(any(entry["path"] == path for entry in entries(workspace, folder))
                and read(workspace, path) == text, "File readback differs")
    require({r["path"]: r["text"] for r in export_files(workspace)} == expected,
            "File tree differs after import")
    print(f"Verified {len(rows)} files")


def historical(workspace, kind):
    notes = kind == "notes"
    path = "notes/Notes" if notes else "tasks/Issues"
    root = cli(workspace, "read", path)
    require(root["kind"] == ("notes.pages" if notes else "tasks.issues")
            and not root.get("cursor"), "Unexpected or incomplete historical collection")
    rows = []
    metadata = cli(workspace, "read", "notes/Notebook" if notes else "tasks/Tasks")
    require(not metadata.get("cursor") and not metadata["children"]
            and metadata["fields"]["tags" if notes else "areas"] == [],
            "Tags or projects require manual export")
    indices = {}
    for child in root["children"]:
        require(child["item"] not in indices, "Duplicate source record")
        indices[child["item"]] = len(indices)
        require(child["list"] == ("pages" if notes else "issues")
                and child["path"].startswith(path + "/"), "Unexpected child")
        page = cli(workspace, "read", child["path"])
        require(not page.get("cursor") and not page["children"], "Nested or incomplete record")
        fields = page["fields"]
        title = fields["title"]
        if notes:
            require(page["kind"] == "notes.page" and fields["item"] == child["item"]
                    and set(fields) == {"kind", "item", "title", "parent", "body", "markdown", "blocks"}
                    and fields["blocks"] == 1,
                    "Unknown or multi-block note requires manual export")
            result = cli(workspace, "do", "notes/Notebook#export-markdown-content",
                         "title=" + title)["result"]
            require(result["notes"] == 1 and result["title"] == title
                    and result["format"] == "markdown", "Unexpected note export")
            raw = subprocess.run(["tilo", "-w", str(workspace), "files", "get",
                                  result["content"]], stdout=subprocess.PIPE)
            require(raw.returncode == 0 and len(raw.stdout) == result["bytes"], "Export failed")
            heading = f"# {title}\n\n"
            document = raw.stdout.decode()
            require(document.startswith(heading), "Note title differs")
            markdown = document[len(heading):].removesuffix("\n")
            require(not any(x in markdown for x in ("[", "]", "tilo:", "://")),
                    "Linked content requires manual export")
            row = {"title": title, "body": markdown}
            if fields["parent"] is not None:
                row["parent"] = indices[fields["parent"]]
            rows.append(row)
        else:
            require(page["kind"] == "tasks.issues.issues", "Unknown issue format")
            allowed = {"number", "title", "rank", "status", "created_ms", "author", "author_name"}
            empty = {"body": "", "assignee": None, "assigned_by": None, "assigned_ms": 0,
                     "labels": [], "parent": None, "links": [], "area": None, "due_ms": None,
                     "priority": None, "estimate": None, "attachments": [], "comments": [],
                     "origin": None, "url": None, "work": None}
            blocked = [key for key, value in fields.items()
                       if key not in allowed and (key not in empty or value != empty[key])]
            require(not blocked and fields["status"] in ("backlog", "done"),
                    f"Issue {fields['number']} requires manual export. Check status and {blocked}")
            rows.append({"title": title, "done": fields["status"] == "done"})
    return rows


def native_record(kind, row):
    # Only the defaults exposed by the native record reader can be discarded.
    data = dict(row)
    result = {"title": data.pop("title")}
    empty = {"count": 0}
    if kind == "notes":
        result["body"] = data.pop("body")
        if "parent" in data:
            result["parent"] = data.pop("parent")
        result["pinned"] = data.pop("pinned")
        defaults = dict(images=empty, archived=False, tags=empty,
                        reactions=empty, reacted="", source="", origin="", by="", service="",
                        page="", created="", updated="", chosen="", chosen_count=0)
    else:
        done = data.pop("done")
        result["done"] = done
        data.pop("number")
        priority = data.pop("priority")
        require(isinstance(priority, dict) and set(priority) == {"variant"},
                "Unexpected native task priority")
        result["priority"] = priority["variant"]
        defaults = dict(notes="", status={"variant": "done" if done else "backlog"},
                        due=None, at=None, remind=None, assignee=None, contact=None,
                        assigned_by=None, assigned_at=None, assignment_generation=None,
                        resume_after_run=None, labels=empty, project=None,
                        estimate=None, parent=None, attachments={"count": 0, "items": []},
                        origin=None, url=None, work=None, handoff=None, attempts=empty,
                        waiting_for="", waiting_until=None, waiting_on="", related=empty)
    changed = sorted(k for k in data.keys() | defaults.keys()
                     if k not in data or k not in defaults or data[k] != defaults[k])
    require(not changed, f"Native {kind} require manual review: {changed}")
    return result


def records(workspace, app, collection, addresses=None, *, source=False):
    listing = cli(workspace, "ls", app)
    require(not listing.get("cursor"), "Incomplete app listing")
    root = "Notebook" if collection == "notes" else "Tasks"
    roots = [row for row in listing["rows"] if row["reads"] and row["kind"] == f"tl.{app}.{root}"]
    if not roots:
        require(any(row["id"] == "tl:" + app and not row["has_children"]
                    for row in listing["rows"]), "Cannot establish an empty collection")
        return []
    require(len(roots) == 1, "Ambiguous collection")
    page = cli(workspace, "read", roots[0]["path"])
    require(not page.get("cursor"), "Incomplete read")
    fields = page["fields"]["fields"]
    if source:
        if collection == "notes":
            require(set(fields) == {"notes", "tags", "notice"} and not fields["notice"]
                    and fields["tags"]["count"] == 0, "Review notebook metadata or tags")
        else:
            require(set(fields) == {"items", "projects", "origins", "numbers"}
                    and fields["origins"]["count"] == 0, "Review task origins or metadata")
    group = fields[collection]
    items = group.get("items", [])
    require(len(items) == group["count"], "Truncated collection")
    for key in ("projects", "sections"):
        if key in fields:
            require(fields[key]["count"] == 0, f"Keep {key} and their tasks together on source")
    rows = []
    positions = {}
    for item in items:
        address = item["item"]
        require(address not in positions, "Duplicate native record")
        if addresses is not None:
            addresses.append(address)
        row = item["fields"]
        if collection == "notes":
            if source:
                # The native exporter trims the body and elides a matching first heading.
                plain = row["body"]
                require(plain and plain.strip() == plain and not plain.startswith(row["title"])
                        and "\n" not in plain and "\r" not in plain,
                        "Review empty, multiline, padded or title-prefixed note bodies")
            parent = row.pop("parent")
            if parent is not None:
                row["parent"] = positions["tl:" + app + ":" + parent["id"]]
            paths = [r["path"] for r in listing["rows"] if r["id"] == item["item"]]
            require(len(paths) == 1, "Cannot locate native note")
            markdown = cli(workspace, "do", paths[0] + "#export_markdown")["result"]
            heading = "# " + row["title"] + "\n\n"
            require(markdown.startswith(heading), "Note title differs")
            row["body"] = markdown[len(heading):]
        positions[address] = len(rows)
        rows.append(row)
    return rows


def simple(kind, rows):
    result = []
    ancestors = []
    for index, row in enumerate(rows):
        require(isinstance(row, dict), "Invalid record")
        data = dict(row)
        title = data.pop("title")
        require(isinstance(title, str) and title.strip() == title and title, "Invalid title")
        field = "body" if kind == "notes" else "done"
        value = data.pop(field)
        require(isinstance(value, str if kind == "notes" else bool), "Unexpected value")
        record = {"title": title, field: value}
        if kind == "notes":
            pinned = data.pop("pinned", False)
            require(type(pinned) is bool, "Invalid note pin")
            if pinned:
                record["pinned"] = True
            require(not any(x in value for x in ("[", "]", "tilo:", "://")),
                    "Linked content requires manual export")
            if "parent" in data:
                parent = data.pop("parent")
                require(type(parent) is int and parent in ancestors, "Invalid note hierarchy")
                record["parent"] = parent
                ancestors = ancestors[:ancestors.index(parent) + 1]
            else:
                ancestors = []
            ancestors.append(index)
        else:
            priority = data.pop("priority", "none")
            require(priority in ("none", "low", "medium", "high", "urgent"),
                    "Invalid task priority")
            if priority != "none":
                record["priority"] = priority
        unsupported = sorted(data)
        require(not unsupported, f"{kind} record {index + 1} needs review: {unsupported}")
        result.append(record)
    if kind == "notes":
        require(len({r["title"].casefold() for r in result}) == len(result), "Ambiguous note titles")
    return result


def restore(workspace, kind, rows, *, writers_paused=False):
    app = "so.tilo." + kind
    notes = kind == "notes"
    collection = "notes" if notes else "items"

    addresses = []

    def progress(pending=None):
        addresses.clear()
        current = records(workspace, app, collection, addresses)
        actual = simple(kind, [native_record(kind, row) for row in current])
        expected = rows[:len(actual)]
        if pending is not None:
            require(len(actual) == offset + 1, "Destination changed during creation")
            expected[-1] = pending
        require(actual == expected, f"Destination {kind} differ. Check content, pins and priorities "
                "against the archive. Retry only after reviewing the mismatch.")
        return len(current)

    offset = progress()
    if any("pinned" in row or "priority" in row for row in rows[offset:]):
        require(writers_paused, "Pins and priorities require two separate actions. Isolate the "
                "destination, pause all other writers and confirm with --writers-paused.")
    while offset < len(rows):
        end = offset + 1
        initial = dict(rows[offset])
        detail = initial.pop("pinned" if notes else "priority", None)
        args = dict(initial)
        if "parent" in args:
            args["parent"] = addresses[args["parent"]]
        if not notes:
            while (not detail and end < len(rows) and "priority" not in rows[end]
                   and rows[end]["done"] == args["done"]):
                end += 1
            args = {"titles": [row["title"] for row in rows[offset:end]], "done": args["done"]}
        path = app + ("#new_note" if notes else "#new_tasks")
        reply = cli(workspace, "do", "-", calls=[{"path": path, "args": args}])
        require(reply["status"] == "ok" and progress(initial if detail else None) == end,
                "Readback differs. Inspect destination.")
        if detail:
            # Only this creation reply authorizes a second write. A default on retry
            # could be a deliberate edit, indistinguishable from an interrupted copy.
            made = reply["steps"][0]["result"]
            if not notes:
                made, = made
            address = addresses[offset]
            require(address == f"tl:{app}:" + made["id"], "Created record differs")
            action = "pin" if notes else "set_priority_" + detail
            call = {"path": f"{app}/{made['id']}#{action}",
                    "args": {"pinned": True} if notes else {}}
            created = addresses.copy()
            progress(initial)
            require(addresses == created, "Destination records changed before metadata update")
            reply = cli(workspace, "do", "-", calls=[call])
            require(reply["status"] == "ok" and progress() == end and addresses == created,
                    "Metadata readback differs. Inspect destination.")
        offset = end
    print(f"Verified {offset} {kind}")


def unique_object(pairs):
    result = dict(pairs)
    require(len(result) == len(pairs), "Duplicate archive key")
    return result


def snapshot(workspace, kind, native=False):
    if kind == "files":
        rows = export_files(workspace)
        files_by_path(rows)
        return rows
    if native:
        rows = records(workspace, "so.tilo." + kind, "notes" if kind == "notes" else "items",
                       source=True)
        return simple(kind, [native_record(kind, row) for row in rows])
    return simple(kind, historical(workspace, kind))


def require_owner(workspace):
    account = subprocess.run(["tilo", "--json", "do", "account/workspaces#list"],
                             check=True, stdout=subprocess.PIPE)
    workspaces = json.loads(account.stdout)["result"]["workspaces"]
    require(any(w["id"] == str(workspace) and w["role"] == "owner" and w["kept_here"]
                for w in workspaces), "Choose a local workspace you own")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=["export", "import", "inspect"])
    parser.add_argument("kind", choices=["notes", "tasks", "files"])
    parser.add_argument("workspace", type=UUID)
    parser.add_argument("file", type=Path)
    parser.add_argument("--confirm-destination", type=UUID)
    parser.add_argument("--writers-paused", action="store_true",
                        help="Confirm exclusive offline access for non-atomic pin and priority writes")
    parser.add_argument("--native-source", action="store_true",
                        help="Read native Notes, Tasks or Files from a local workspace you own")
    args = parser.parse_args()
    if args.native_source and args.operation == "import":
        parser.error("--native-source is only for inspect and export")
    kind = args.kind
    os.umask(0o077)
    if args.native_source:
        require_owner(args.workspace)
    if args.operation == "inspect":
        report = {"kind": kind, "outside_scope": [
            "Other collections and inbound references", "Identity, membership and grants",
            "History, authorship and original identifiers", "Issue links and attachments",
            "Binary files and note embeds"]}
        try:
            if kind == "files":
                report["unsupported"] = []
                rows = export_files(args.workspace, unsupported=report["unsupported"])
                files_by_path(rows)
                if report["unsupported"]:
                    report["retain_entire_collection"] = True
            else:
                rows = snapshot(args.workspace, kind, args.native_source)
            report["readable_records"] = len(rows)
        except (ValueError, KeyError, TypeError, OSError, subprocess.CalledProcessError) as error:
            report["retain_entire_collection"] = True
            report["reason"] = str(error) if type(error) is ValueError else "Read failed"
        with args.file.open("x", encoding="utf-8") as out:
            json.dump(report, out, indent=2)
        require("retain_entire_collection" not in report, "Review the collection manifest")
    elif args.operation == "export":
        rows = snapshot(args.workspace, kind, args.native_source)
        require(rows, "No records found. No archive written.")
        data = snapshot(args.workspace, kind, args.native_source)
        require(data == rows, "Source changed during export")
        with args.file.open("x", encoding="utf-8") as out:
            json.dump({"version": 1, "source": str(args.workspace), "kind": kind, "rows": data}, out)
        print(f"Exported {len(data)} {kind}")
    else:
        require(args.confirm_destination == args.workspace, "Confirm the exact destination UUID")
        archive = json.loads(args.file.read_bytes(), object_pairs_hook=unique_object)
        require(set(archive) == {"version", "source", "kind", "rows"}
                and isinstance(archive["rows"], list), "Unexpected archive fields")
        require(type(archive["version"]) is int and archive["version"] == 1 and archive["kind"] == kind and archive["rows"]
                and UUID(archive["source"]) != args.workspace, "Invalid archive or same workspace")
        require_owner(args.workspace)
        if kind == "files":
            restore_files(args.workspace, archive["rows"])
        else:
            restore(args.workspace, kind, simple(kind, archive["rows"]),
                    writers_paused=args.writers_paused)


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, TypeError, OSError, subprocess.CalledProcessError) as error:
        reason = str(error) if type(error) is ValueError else "CLI, archive or filesystem error"
        sys.exit(f"Transfer stopped: {reason}")
