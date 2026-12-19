"""Copy historical Notes, Tasks and text files through two separately authorized Tilo CLIs."""

import argparse
import contextlib
import json
import os
import subprocess
import sys
import unicodedata
from pathlib import Path
from uuid import UUID, uuid4


# Files accepts at most this many bytes of text in one create-only write.
MAX_TEXT_BYTES = 256 * 1024


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def cli(workspace, *args, calls=None):
    command = ["tilo", "--json", "-w", str(workspace), *args]
    result = subprocess.run(command, check=True, stdout=subprocess.PIPE,
                            input=json.dumps(calls).encode() if calls else None)
    return json.loads(result.stdout)


def parts(path):
    # Files routes a leading slash or tilde to a computer's own disk.
    require(isinstance(path, str) and not path.startswith(("/", "~")),
            "Choose a relative path inside the workspace")
    names = path.split("/")
    require(all(x and x.strip() == x and len(x.encode()) <= 255 and x not in (".", "..") and not x.startswith("-")
                and x == unicodedata.normalize("NFC", x) and x.isprintable()
                and not any(c in x for c in "\\\0\r\n") for x in names), "Unsafe path")
    return names


def file_result(workspace, action, *args):
    reply = cli(workspace, "do", action, *args)
    require(isinstance(reply, dict) and reply.get("status") == "ok"
            and isinstance(reply.get("result"), dict),
            "Files did not complete the read")
    return reply["result"]


def entries(workspace, folder):
    # The CLI parses option values as JSON and treats a bare @- as stdin.
    args = ["folder=" + json.dumps(folder)] if folder else []
    rows = []
    total = None
    while True:
        start = len(rows)
        cursor = [f"from={start}"] if start else []
        page = file_result(workspace, "files#list", *args, *cursor)
        if total is None:
            total = page["total"]
        # A historical listing that fits in one answer need not carry a cursor.
        position = page.get("from", 0 if not start and page["next"] is None else None)
        require(page["folder"] == folder and type(page["total"]) is int and page["total"] == total
                and type(position) is int and position == start
                and isinstance(page["entries"], list), "Folder listing changed during the read")
        rows.extend(page["entries"])
        if page["next"] is None:
            require(len(rows) == total == len({row["name"] for row in rows}),
                    "Incomplete or repeated folder entries")
            return rows
        require(type(page["next"]) is int and start < page["next"] == len(rows) < total,
                "Incomplete folder listing")


def file_version(row, *, optional=False):
    require(type(row.get("size")) is int and 0 <= row["size"] <= MAX_TEXT_BYTES,
            "Files accepts up to 256 KiB of text")
    # A single legacy response can lack both fields. Never accept partial
    # identity information, or a missing version for an explicit selection.
    if optional and "id" not in row and "changed" not in row:
        return None
    require(isinstance(row.get("id"), str) and row["id"] and type(row.get("changed")) is int
            and row["changed"] >= 0,
            "Files did not identify this version of the file")
    return row["id"], row["changed"], row["size"]


def read(workspace, path, *, version=None, source_versions=None):
    parts(path)
    if source_versions is not None and path in source_versions and version is not None:
        require(source_versions[path] == version, "Source changed during export")

    def fetch(offset):
        args = ["file=" + json.dumps(path)]
        if offset:
            args.append(f"from={offset}")
        page = file_result(workspace, "files#read-text", *args)
        require(page["file"] == path and type(page["from"]) is int and page["from"] == offset
                and isinstance(page["text"], str), "Invalid text page")
        return page

    first = page = fetch(0)
    observed = file_version(first, optional=version is None)
    size = first["size"]
    if version is not None:
        require(observed == version, "File changed after listing")
    if source_versions is not None:
        # Even when a legacy listing lacks IDs, retain the version the read
        # returned. These identities never enter the portable archive.
        require(source_versions.setdefault(path, observed) == observed, "Source changed during export")

    # The cursor counts Unicode characters. The write limit and final check use bytes.
    chunks = [first["text"]]
    offset = len(first["text"])
    total = first.get("total", offset)
    require(type(total) is int and 0 <= total <= size, "Invalid text length")
    while page["next"] is not None:
        require(page["text"] and type(page["next"]) is int
                and page["next"] == offset < total, "Incomplete text page")
        page = fetch(offset)
        require(observed is not None and file_version(page) == observed and type(page.get("total")) is int
                and page["total"] == total, "File changed between pages")
        chunks.append(page["text"])
        offset += len(page["text"])
    result = "".join(chunks)
    require(total == offset and len(result.encode()) == size, "Incomplete text file")
    return result


def selected_entries(workspace, paths):
    """List just the containing folders. Never descend into a selected directory."""
    require(paths, "Select at least one file")
    validate_paths(paths)
    folders = {}
    selected = []
    for index, path in enumerate(paths, 1):
        folder, _, name = path.rpartition("/")
        if folder not in folders:
            folders[folder] = {entry["name"]: entry for entry in entries(workspace, folder)}
        match = folders[folder].get(name)
        require(match is not None and match["path"] == path and match["kind"] == "file",
                f"Selection {index} must name one visible file. Check the exact path and access.")
        selected.append((folder, match))
    return selected


def export_files(workspace, folder="", unsupported=None, *, only=None, versions=None, native=False):
    rows = []
    listing = (selected_entries(workspace, only) if only is not None
               else ((folder, entry) for entry in entries(workspace, folder)))
    for parent, entry in listing:
        path = entry["path"]
        require(parts(path) == ([*parts(parent)] if parent else []) + [entry["name"]],
                "Unexpected file path")
        if entry["kind"] == "folder":
            children = export_files(workspace, path, unsupported, versions=versions, native=native)
            if unsupported is not None and not children:
                unsupported.append({"folder": path, "reason": "No readable files"})
                continue
            require(children, "Empty folder requires manual export")
            rows.extend(children)
        else:
            require(entry["kind"] == "file", "Unknown file type")
            try:
                version = file_version(entry, optional=only is None and not native)
                text = read(workspace, path, version=version, source_versions=versions)
                require(len(text.encode()) == entry["size"], "File size changed")
            except (ValueError, subprocess.CalledProcessError) as error:
                reason = (str(error) if type(error) is ValueError else
                          "Files could not read this file as text. Check the format and your access.")
                if unsupported is None:
                    guidance = "Run inspect files with the same selection."
                    raise ValueError(f"{reason.rstrip('.')}. {guidance}") from error
                problem = {"file": path, "reason": reason}
                if type(entry.get("size")) is int and entry["size"] >= 0:
                    problem["bytes"] = entry["size"]
                unsupported.append(problem)
                continue
            rows.append({"path": path, "text": text})
    return rows


def validate_paths(paths):
    names = {}
    folders = set()
    seen = set()
    for path in paths:
        components = parts(path)
        for end in range(1, len(components) + 1):
            prefix = "/".join(components[:end])
            require(names.setdefault(prefix.casefold(), prefix) == prefix, "Ambiguous path")
            if end < len(components):
                folders.add(prefix)
        require(path not in seen, "Duplicate path")
        seen.add(path)
    require(not folders.intersection(seen), "File also used as folder")
    return folders


def file_plan(rows):
    for row in rows:
        require(isinstance(row, dict) and set(row) == {"path", "text"}
                and isinstance(row["text"], str), "Invalid file")
        require(len(row["text"].encode()) <= MAX_TEXT_BYTES, "Files accepts up to 256 KiB of text")
    folders = validate_paths(row["path"] for row in rows)
    return {row["path"]: row["text"] for row in rows}, folders


def destination_index(workspace, sizes, folders):
    """Refuse an unexpected tree from its metadata before opening any file."""
    found = {}
    pending = [""]
    conflict = "Destination contains other files or folders. Nothing replaced."
    while pending:
        parent = pending.pop()
        listing = entries(workspace, parent)
        require(listing or not parent, conflict)
        for entry in listing:
            path = entry["path"]
            require(parts(path) == ([*parts(parent)] if parent else []) + [entry["name"]], conflict)
            if entry["kind"] == "folder":
                require(path in folders and entry.get("size") is None, conflict)
                pending.append(path)
            else:
                require(entry["kind"] == "file" and path in sizes and path not in found
                        and type(entry.get("size")) is int and entry["size"] == sizes[path], conflict)
                found[path] = file_version(entry, optional=True)
    return found


def restore_files(workspace, rows):
    expected, folders = file_plan(rows)
    sizes = {path: len(text.encode()) for path, text in expected.items()}
    present = destination_index(workspace, sizes, folders)
    for path, version in present.items():
        require(read(workspace, path, version=version) == expected[path],
                "Destination contains different text. Nothing replaced.")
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
        after = destination_index(workspace, sizes, folders)
        require(path in after and after == {**present, path: after[path]},
                "Destination changed during file creation")
        require(read(workspace, path, version=after[path]) == text, "File readback differs")
        present = after
    final = destination_index(workspace, sizes, folders)
    require(final == present and final.keys() == expected.keys(), "File tree differs after import")
    for path, version in final.items():
        require(read(workspace, path, version=version) == expected[path], "File readback differs")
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


def app_listing(workspace, app):
    rows = []
    paths = set()
    seen = set()
    args = []
    while True:
        listing = cli(workspace, "ls", app, *args)
        require(isinstance(listing, dict) and not listing.get("cursor") and not listing.get("unread")
                and isinstance(listing["rows"], list), "Incomplete app listing")
        require(not listing.get("truncated"), "Incomplete app listing")
        for row in listing["rows"]:
            path = row["path"]
            require(isinstance(path, str) and path and path not in paths, "Overlapping app listing")
            paths.add(path)
            rows.append(row)
        cursor = listing.get("next_cursor")
        if cursor is None:
            require(not listing.get("left"), "Incomplete app listing")
            return rows
        require(isinstance(cursor, str) and cursor and cursor not in seen, "Invalid listing cursor")
        seen.add(cursor)
        args = ["--cursor", cursor]


def collection_items(workspace, root, collection, source):
    prefix = "tl:so.tilo." + ("notes" if collection == "notes" else "tasks") + ":"
    require(isinstance(root["id"], str) and root["id"].startswith(prefix), "Unexpected collection root")
    page = cli(workspace, "read", root["path"])
    require(isinstance(page, dict) and not page.get("cursor"), "Incomplete read")
    record = page["fields"]
    require(isinstance(record, dict) and record.get("item") == root["id"]
            and not page.get("truncated") and not page.get("next_cursor"), "Unexpected collection root")
    fields = record["fields"]
    require(isinstance(fields, dict), "Incomplete collection fields")
    if source:
        if collection == "notes":
            require(set(fields) == {"notes", "tags", "notice"} and not fields["notice"]
                    and fields["tags"]["count"] == 0, "Review notebook metadata or tags")
        else:
            require(set(fields) == {"items", "projects", "origins", "numbers"}
                    and fields["origins"]["count"] == 0, "Review task origins or metadata")
    for key in ("projects", "sections"):
        if key in fields:
            require(fields[key]["count"] == 0, f"Keep {key} and their tasks together on source")

    # A native collection has its own continuation. Its count describes
    # only this page, even when the enclosing resource has no cursor.
    metadata = {k: v for k, v in fields.items() if k != collection}
    seen = set()
    items = []
    confirming_end = False
    while True:
        require(not record.get("truncated") and not record.get("cursor")
                and not record.get("next_cursor"), "Incomplete collection read")
        group = record["fields"][collection]
        require(isinstance(group, dict) and not group.get("cursor")
                and not group.get("next_cursor"), "Unexpected collection page")
        part = group.get("items")
        require(isinstance(part, list) and type(group["count"]) is int and len(part) == group["count"]
                and not group.get("truncated"), "Incomplete collection page")
        if confirming_end:
            require(not part and group.get("next") is None, "Missing collection continuation")
            return items
        require(part or not items, "Empty collection continuation")
        for item in part:
            address = item["item"]
            require(isinstance(address, str) and address.startswith(prefix) and len(address) > len(prefix)
                    and address != root["id"] and address not in seen, "Invalid or duplicate native record")
            seen.add(address)
        items.extend(part)
        after = group.get("next")
        if after is None:
            # At the native page boundary a lost continuation looks exactly like
            # a complete page. Ask after its last item and require an empty page.
            if len(part) < 25:
                return items
            confirming_end = True
            after = part[-1]["item"]
        require(part and after == part[-1]["item"], "Invalid collection continuation")
        args = ["field=" + collection, "after=" + json.dumps(after)]
        if confirming_end:
            args.append("limit=1")
        reply = cli(workspace, "do", root["path"] + "#read", *args)
        require(isinstance(reply, dict) and reply.get("status") == "ok"
                and not reply.get("truncated") and not reply.get("cursor") and not reply.get("next_cursor")
                and isinstance(reply.get("result"), dict), "Could not read the rest of the collection")
        record = reply["result"]
        require(record.get("item") == root["id"] and isinstance(record.get("fields"), dict)
                and {k: v for k, v in record["fields"].items() if k != collection} == metadata,
                "Collection changed during the read")


def note_markdown(workspace, path, address, row, source):
    title, plain = row["title"], row["body"]
    require(isinstance(title, str), "Incomplete note title")
    if isinstance(plain, dict) and plain.get("truncated") is True:
        # A collection row may have only a preview. Validate the complete
        # item against the preview before trusting the Markdown action.
        full = cli(workspace, "read", path)
        require(isinstance(full, dict) and not full.get("cursor") and isinstance(full.get("fields"), dict)
                and full["fields"].get("item") == address, "Cannot confirm the full note")
        body = full["fields"]["fields"]["body"]
        require(isinstance(body, str) and type(plain["chars"]) is int and len(body) == plain["chars"]
                and isinstance(plain["text"], str) and plain["text"] and body.startswith(plain["text"]),
                "Note changed or its full text was cut. Review it before copying.")
        plain = body
    require(isinstance(plain, str), "Incomplete note text")
    # Export trims whitespace. A padded destination could otherwise compare
    # equal to the archive after a local edit.
    require(plain.strip() == plain, "Review leading or trailing whitespace in the note")
    if source:
        require(plain and not plain.startswith(title) and "\n" not in plain and "\r" not in plain,
                "Review empty, multiline or title-prefixed note bodies")
    reply = cli(workspace, "do", path + "#export_markdown")
    heading = "# " + title + "\n\n"
    require(isinstance(reply, dict) and reply.get("status") == "ok" and isinstance(reply.get("result"), str)
            and reply["result"].startswith(heading), "Incomplete note export or different title")
    return reply["result"][len(heading):]


def records(workspace, app, collection, addresses=None, *, source=False, unsupported=None, maximum=None):
    listing = app_listing(workspace, app)
    root = "Notebook" if collection == "notes" else "Tasks"
    roots = [row for row in listing if row["reads"] and row["kind"] == f"tl.{app}.{root}"]
    if not roots:
        require(any(row["id"] == "tl:" + app and not row["has_children"]
                    for row in listing), "Cannot establish an empty collection")
        return []
    require(len(roots) == 1, "Ambiguous collection")
    items = collection_items(workspace, roots[0], collection, source)
    require(maximum is None or len(items) <= maximum,
            "Destination has extra records. Review it before retrying.")
    kind = "notes" if collection == "notes" else "tasks"
    paths = {}
    if collection == "notes":
        for entry in listing:
            paths.setdefault(entry.get("id"), []).append(entry["path"])
    rows = []
    positions = {}
    for index, item in enumerate(items):
        address = item["item"]
        if addresses is not None:
            addresses.append(address)
        fields = item["fields"]
        require(isinstance(fields, dict), "Incomplete record")
        try:
            # Reject attachments and embeds before requesting an export.
            row = native_record(kind, fields) if source else dict(fields)
            if collection == "notes":
                parent = row.pop("parent")
                if parent is not None:
                    row["parent"] = positions["tl:" + app + ":" + parent["id"]]
                require(len(paths.get(address, [])) == 1, "Cannot locate native note")
                row["body"] = note_markdown(workspace, paths[address][0], address, row, source)
            rows.append(row)
        except subprocess.CalledProcessError as error:
            raise ValueError(f"Could not read {kind} record {index + 1}. Review the record and access.") from error
        except (ValueError, KeyError, TypeError) as error:
            reason = str(error) if type(error) is ValueError else "Incomplete record or unknown parent"
            if unsupported is None:
                where = "Source" if source else "Destination"
                raise ValueError(f"{where} {kind} record {index + 1}. {reason}") from error
            problem = {"record": index + 1, "reason": reason}
            for field in ("attachments", "images"):
                group = fields.get(field)
                if isinstance(group, dict) and type(group.get("count")) is int and group["count"] > 0:
                    problem[field] = group["count"]
            unsupported.append(problem)
        positions[address] = index
    require(not unsupported, "Review the listed records. Keep the entire collection on the source.")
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


def created_ids(workspace, path, args, *, notes, count):
    guidance = ("Destination creation unconfirmed. Keep the existing records. "
                "Check the destination before retrying or use a fresh destination.")
    try:
        reply = cli(workspace, "do", "-", calls=[{"path": path, "args": args}])
        require(isinstance(reply, dict) and reply.get("status") == "ok"
                and isinstance(reply.get("steps"), list) and len(reply["steps"]) == 1, guidance)
        step = reply["steps"][0]
        require(isinstance(step, dict) and step.get("status") == "ok" and step.get("path") == path,
                guidance)
        made = [step["result"]] if notes else step["result"]
        require(isinstance(made, list) and len(made) == count, guidance)
        ids = [record["id"] for record in made]
        require(all(isinstance(key, str) and key.strip() == key and key for key in ids)
                and len(set(ids)) == count, guidance)
        return ids
    except (subprocess.CalledProcessError, KeyError, TypeError, ValueError, OSError) as error:
        raise ValueError(guidance) from error


def restore(workspace, kind, rows, *, writers_paused=False):
    app = "so.tilo." + kind
    notes = kind == "notes"
    collection = "notes" if notes else "items"

    addresses = []

    def progress(pending=None, *, retry=False):
        previous = addresses.copy()
        addresses.clear()
        current = records(workspace, app, collection, addresses, maximum=len(rows))
        require(addresses[:len(previous)] == previous, "Destination records changed during the copy. "
                "Keep and inspect the destination before retrying.")
        actual = simple(kind, [native_record(kind, row) for row in current])
        expected = rows[:len(actual)]
        if pending is not None:
            require(len(actual) == offset + 1, "Destination changed during creation")
            expected[-1] = pending
        elif retry and actual and actual[:-1] == expected[:-1]:
            # A retry has no creation receipt. A default value could also be
            # an intentional edit. Explain the mismatch without writing it.
            field = "pinned" if notes else "priority"
            initial = dict(expected[-1])
            if initial.pop(field, None) is not None and actual[-1] == initial:
                raise ValueError(f"Destination {kind} record {len(actual)} matches except for {field}. "
                                 "Creation may have stopped before that step, or someone edited it. "
                                 "Compare it with the archive before retrying. No metadata was changed.")
        require(actual == expected, f"Destination {kind} differ. Check content, pins and priorities "
                "against the archive. Retry only after reviewing the mismatch.")
        return len(current)

    offset = progress(retry=True)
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
        # Bind every new position before the first readback. Equal content
        # alone cannot identify the record a later child or pin must target.
        ids = created_ids(workspace, path, args, notes=notes, count=end - offset)
        addresses.extend(f"tl:{app}:{key}" for key in ids)
        require(progress(initial if detail else None) == end, "Readback differs. Inspect destination.")
        if detail:
            # Only this creation reply authorizes a second write. A default on retry
            # could be a deliberate edit, indistinguishable from an interrupted copy.
            action = "pin" if notes else "set_priority_" + detail
            call = {"path": f"{app}/{ids[0]}#{action}",
                    "args": {"pinned": True} if notes else {}}
            progress(initial)
            reply = cli(workspace, "do", "-", calls=[call])
            require(reply["status"] == "ok" and progress() == end,
                    "Metadata readback differs. Inspect destination.")
        offset = end
    print(f"Verified {offset} {kind}")


def unique_object(pairs):
    result = dict(pairs)
    require(len(result) == len(pairs), "Duplicate archive key")
    return result


def snapshot(workspace, kind, native=False, *, only=None, versions=None, unsupported=None):
    if kind == "files":
        rows = export_files(workspace, only=only, versions=versions, native=native)
        file_plan(rows)
        return rows
    if native:
        addresses = []
        rows = records(workspace, "so.tilo." + kind, "notes" if kind == "notes" else "items",
                       addresses, source=True, unsupported=unsupported)
        if versions is not None:
            require(versions.setdefault(kind, addresses) == addresses, "Source changed during export")
        return simple(kind, rows)
    return simple(kind, historical(workspace, kind))


def require_owner(workspace):
    account = subprocess.run(["tilo", "--json", "do", "account/workspaces#list"],
                             check=True, stdout=subprocess.PIPE)
    reply = json.loads(account.stdout)
    require(isinstance(reply, dict) and reply.get("status") == "ok",
            "Could not confirm workspace ownership")
    workspaces = reply["result"]["workspaces"]
    require(any(w["id"] == str(workspace) and w["role"] == "owner" and w["kept_here"] is True
                for w in workspaces), "Choose a local workspace you own")


def publish(path, data, *, indent=None):
    """Finish a private file before making its requested name visible."""
    require(path.name and path.name != "..", "Choose a new output filename")
    with contextlib.ExitStack() as resources:
        # Keep the same parent for creation, publication and cleanup, even if
        # a directory is renamed. Do not follow symlinks in the output path.
        parent = None
        for part in path.parent.parts or (".",):
            parent = os.open(part, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW, dir_fd=parent)
            resources.callback(os.close, parent)

        staging = f".tilo-transfer-{uuid4().hex}.tmp"
        require(staging != path.name, "Choose a different output filename")
        flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
        fd = os.open(staging, flags, 0o600, dir_fd=parent)
        resources.callback(os.close, fd)

        def still_ours():
            staged = os.stat(staging, dir_fd=parent, follow_symlinks=False)
            return os.path.samestat(staged, os.fstat(fd))

        try:
            with os.fdopen(fd, "w", encoding="utf-8", closefd=False) as out:
                json.dump(data, out, indent=indent)
                out.flush()
                os.fsync(fd)
            require(still_ours(), "Temporary output changed during export")
            # link creates the final name only if absent, including when a
            # second exporter or a dangling symlink already owns that name.
            os.link(staging, path.name, src_dir_fd=parent, dst_dir_fd=parent, follow_symlinks=False)
        finally:
            with contextlib.suppress(FileNotFoundError):
                if still_ours():
                    os.unlink(staging, dir_fd=parent)
        try:
            os.fsync(parent)
        except OSError as error:
            raise ValueError("Output complete but directory sync failed. Check the file before retrying.") from error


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
    parser.add_argument("--only-file", action="append", metavar="PATH",
                        help="Inspect or export this exact native workspace file. Repeat for more files.")
    args = parser.parse_args()
    if args.only_file is not None and (not args.native_source or args.kind != "files"
                                       or args.operation == "import"):
        parser.error("--only-file requires inspect or export files with --native-source")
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
                if args.only_file is not None:
                    report["selected_files"] = args.only_file
                    report["outside_scope"].append("Every file outside the selection")
                rows = export_files(args.workspace, unsupported=report["unsupported"],
                                    only=args.only_file, native=args.native_source)
                file_plan(rows)
                if report["unsupported"]:
                    report["retain_entire_collection"] = True
            else:
                if args.native_source:
                    report["unsupported"] = []
                rows = snapshot(args.workspace, kind, args.native_source,
                                unsupported=report.get("unsupported"))
            report["readable_records"] = len(rows)
        except (ValueError, KeyError, TypeError, OSError, subprocess.CalledProcessError) as error:
            report["retain_entire_collection"] = True
            report["reason"] = str(error) if type(error) is ValueError else "Read failed"
        publish(args.file, report, indent=2)
        require("retain_entire_collection" not in report, "Review the collection manifest")
    elif args.operation == "export":
        versions = {}
        rows = snapshot(args.workspace, kind, args.native_source, only=args.only_file, versions=versions)
        require(rows, "No records found. No archive written.")
        data = snapshot(args.workspace, kind, args.native_source, only=args.only_file, versions=versions)
        require(data == rows, "Source changed during export")
        publish(args.file, {"version": 1, "source": str(args.workspace), "kind": kind, "rows": data})
        label = "selected files" if args.only_file is not None else kind
        print(f"Exported {len(data)} {label}")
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
    except FileExistsError:
        sys.exit("Transfer stopped: output already exists. Choose a new filename.")
    except (ValueError, KeyError, TypeError, OSError, subprocess.CalledProcessError) as error:
        reason = str(error) if type(error) is ValueError else "CLI, archive or filesystem error"
        sys.exit(f"Transfer stopped: {reason}")
