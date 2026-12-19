"""Offline transfer checks with fictional CLI replies. No daemon or profile is opened."""

import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import threading
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from unittest.mock import patch
from uuid import uuid4

SCRIPT = Path(__file__).resolve().parents[1] / "workspace-transfer" / "transfer.py"
spec = importlib.util.spec_from_file_location("workspace_transfer", SCRIPT)
transfer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(transfer)


# The first page ends between the CR and LF, after more bytes than characters.
FIRST = "\ufeffSite,Depth\r\n" + "Fårö,12\r\n" * 7280 + "  \r"
LAST = "\n灯台,4 ⚓\r\n  "
PATH = "Survey/Depths.csv"
FILE = dict(name="Depths.csv", path=PATH, kind="file", id="depths", changed=404,
            size=len((FIRST + LAST).encode()))
FOLDER = {"folder": "Survey", "from": 0, "total": 3, "next": None, "entries": [
    FILE, dict(name="Reef.png", path="Survey/Reef.png", kind="file", id="reef", changed=404, size=73),
    dict(name="Drafts", path="Survey/Drafts", kind="folder", size=None)]}
START = {"file": PATH, "id": "depths", "changed": 404, "size": FILE["size"],
         "text": FIRST, "from": 0, "next": 65536, "total": 65536 + len(LAST)}
END = {**START, "text": LAST, "from": 65536, "next": None}


def answer(result):
    return subprocess.CompletedProcess([], 0, json.dumps({"status": "ok", "result": result}).encode())


def root(*entries):
    return {"folder": "", "from": 0, "total": len(entries), "next": None, "entries": entries}


class FileSelection(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.addCleanup(os.umask, os.umask(0o077))
        self.output = Path(scratch.name) / "transfer.json"
        self.source = str(uuid4())
        self.owner = dict(id=self.source, role="owner", kept_here=True)
        self.account = answer({"workspaces": [self.owner]})
        self.command = ["transfer.py", "export", "files", self.source, str(self.output),
                        "--native-source", "--only-file", PATH]

    def test_only_selected_text_is_read_twice_and_preserved(self):
        other = dict(name="@-", path="@-", kind="file", id="empty", changed=42, size=0)
        root = {"folder": "", "from": 0, "total": 2, "next": None, "entries": [
            other, dict(name="Survey", path="Survey", kind="folder")]}
        empty = {"file": "@-", "id": "empty", "changed": 42, "size": 0, "text": "",
                 "from": 0, "total": 0, "next": None}
        replies = list(map(answer, (FOLDER, root, START, END, empty)))
        with patch.object(sys, "argv", self.command + ["--only-file", "@-"]), \
                patch.object(subprocess, "run", side_effect=[self.account, *replies, *replies]) as run:
            transfer.main()
        prefix = ["tilo", "--json", "-w", self.source, "do"]
        reads = [prefix + ["files#list", 'folder="Survey"'], prefix + ["files#list"],
                 prefix + ["files#read-text", 'file="Survey/Depths.csv"'],
                 prefix + ["files#read-text", 'file="Survey/Depths.csv"', "from=65536"],
                 prefix + ["files#read-text", 'file="@-"']]
        self.assertEqual([call.args[0] for call in run.call_args_list],
                         [["tilo", "--json", "do", "account/workspaces#list"], *reads, *reads])
        self.assertEqual(json.loads(self.output.read_bytes()), {
            "version": 1, "source": self.source, "kind": "files",
            "rows": [{"path": PATH, "text": FIRST + LAST}, {"path": "@-", "text": ""}]})
        self.assertEqual(self.output.stat().st_mode & 0o777, 0o600)

    def test_inspect_reports_the_denied_selection_without_copying_any_text(self):
        command = self.command.copy()
        command[1] = "inspect"
        command += ["--only-file", "Survey/Reef.png"]
        with patch.object(sys, "argv", command), patch.object(subprocess, "run", side_effect=[
                self.account, answer(FOLDER), answer(START), answer(END),
                subprocess.CalledProcessError(1, "tilo")]):
            with self.assertRaisesRegex(ValueError, "Review the collection manifest"):
                transfer.main()
        report = json.loads(self.output.read_bytes())
        self.assertEqual(report["selected_files"], [PATH, "Survey/Reef.png"])
        self.assertEqual(report["readable_records"], 1)
        self.assertEqual([row["file"] for row in report["unsupported"]], ["Survey/Reef.png"])
        self.assertEqual(report["unsupported"][0]["bytes"], 73)
        self.assertIn("access", report["unsupported"][0]["reason"])
        self.assertTrue(report["retain_entire_collection"])
        self.assertNotIn("Site,Depth", self.output.read_text())
        self.assertNotIn("Drafts", self.output.read_text())

    def test_source_must_be_local_and_owned(self):
        for change in (dict(role="editor"), dict(kept_here=False), dict(id=str(uuid4()))):
            account = answer({"workspaces": [self.owner | change]})
            with self.subTest(change=change), patch.object(sys, "argv", self.command), \
                    patch.object(subprocess, "run", side_effect=[account]) as run:
                with self.assertRaisesRegex(ValueError, "local workspace you own"):
                    transfer.main()
                self.assertEqual(run.call_count, 1)
                self.assertFalse(self.output.exists())

    def test_replacement_or_new_revision_between_snapshots_stops_even_with_identical_text(self):
        for change in (dict(id="new-node"), dict(changed=405)):
            relisted = FOLDER | dict(entries=[FILE | change], total=1)
            replies = [self.account, answer(FOLDER), answer(START), answer(END),
                       answer(relisted), answer(START | change), answer(END | change)]
            with self.subTest(change=change), patch.object(sys, "argv", self.command), \
                    patch.object(subprocess, "run", side_effect=replies) as run:
                with self.assertRaisesRegex(ValueError, "Source changed"):
                    transfer.main()
                self.assertEqual(run.call_args_list[-1].args[0][5], "files#list")
                self.assertFalse(self.output.exists())

    def test_two_unchanged_paths_can_hold_the_same_text(self):
        a = dict(name="A", path="A", kind="file", size=4, id="node-a", changed=3)
        b = a | dict(name="B", path="B", id="node-b")
        text = {"text": "北\n", "from": 0, "total": 2, "next": None, "size": 4, "changed": 3}
        bodies = [answer(text | dict(file="A", id="node-a")), answer(text | dict(file="B", id="node-b"))]
        replies = [self.account, answer(root(a, b)), *bodies, answer(root(b, a)), *bodies]
        with patch.object(sys, "argv", self.command[:-1] + ["A", "--only-file", "B"]), \
                patch.object(subprocess, "run", side_effect=replies):
            transfer.main()
        self.assertEqual(json.loads(self.output.read_bytes())["rows"],
                         [{"path": "A", "text": "北\n"}, {"path": "B", "text": "北\n"}])

    def test_whole_tree_export_checks_identity_even_when_only_the_read_has_it(self):
        entry = dict(name="A", path="A", kind="file", size=2)
        body = {"file": "A", "size": 2, "text": "ok", "from": 0, "next": None, "id": "a", "changed": 1}
        for native in (False, True):
            command = self.command[:6] if native else self.command[:5]
            replies = [self.account] if native else []
            for node in ("a", "replacement"):
                listed = entry | dict(id=node, changed=1) if native else entry
                replies.extend([answer(root(listed)), answer(body | dict(id=node))])
            with self.subTest(native=native), patch.object(sys, "argv", command), \
                    patch.object(subprocess, "run", side_effect=replies):
                with self.assertRaisesRegex(ValueError, "Source changed"):
                    transfer.main()
                self.assertFalse(self.output.exists())

    def test_unidentified_and_oversize_selections_stop_at_the_listing(self):
        for change in (dict(id=""), dict(changed=None), dict(size=256 * 1024 + 1)):
            listing = FOLDER | dict(entries=[FILE | change], total=1)
            with self.subTest(change=change), patch.object(sys, "argv", self.command), \
                    patch.object(subprocess, "run", side_effect=[self.account, answer(listing)]) as run:
                with self.assertRaises(ValueError):
                    transfer.main()
                self.assertEqual(run.call_count, 2)
                self.assertFalse(self.output.exists())

    def test_no_fallback_or_partial_archive(self):
        for change in (dict(id="different"), dict(changed=405), dict(size=1), dict(file="Elsewhere"),
                       {"from": 65535}, dict(next=65536), dict(total=1), dict(text=LAST.rstrip())):
            with self.subTest(change=change), patch.object(sys, "argv", self.command), \
                    patch.object(subprocess, "run", side_effect=[
                        self.account, answer(FOLDER), answer(START), answer(END | change)]):
                with self.assertRaises(ValueError):
                    transfer.main()
                self.assertFalse(self.output.exists())
        for final in (answer(END | {"text": LAST.replace("4", "5")}),
                      subprocess.CalledProcessError(1, "tilo")):
            with patch.object(sys, "argv", self.command), patch.object(subprocess, "run", side_effect=[
                    self.account, answer(FOLDER), answer(START), answer(END),
                    answer(FOLDER), answer(START), final]):
                with self.assertRaises(ValueError):
                    transfer.main()
                self.assertFalse(self.output.exists())

    def test_unsafe_and_ambiguous_selections_never_reach_files(self):
        for paths in ([], [""], ["../copy"], ["/outside"], ["~/local"], ["~other/file"],
                      ["A", "A"], ["A", "A/B"], ["Team/A", "team/B"], ["e\u0301.txt"]):
            with self.subTest(paths=paths), patch.object(subprocess, "run") as run:
                with self.assertRaises(ValueError):
                    transfer.export_files(self.source, only=paths)
                run.assert_not_called()

    def test_a_selection_cannot_turn_into_a_folder_copy(self):
        for selected in ("Survey/Drafts", "Survey/missing", "Survey/*"):
            with self.subTest(selected=selected), patch.object(
                    subprocess, "run", side_effect=[answer(FOLDER)]):
                with self.assertRaisesRegex(ValueError, "one visible file"):
                    transfer.export_files(self.source, only=[selected])

    def test_unconfirmed_reads_and_replaced_nodes_are_refused(self):
        cancelled = subprocess.CompletedProcess([], 0, json.dumps({
            "status": "cancelled", "result": START}).encode())
        for first in (cancelled, answer(START | dict(id="replacement")),
                      answer(START | dict(changed=405)), answer(START | dict(next=0))):
            with patch.object(subprocess, "run", side_effect=[answer(FOLDER), first]):
                with self.assertRaises(ValueError):
                    transfer.export_files(self.source, only=[PATH])

    def test_file_beyond_the_first_listing_page_needs_a_complete_listing(self):
        other = [dict(name=f"{n:03}.png", path=f"Survey/{n:03}.png", kind="file") for n in range(200)]
        first = FOLDER | dict(total=201, next=200, entries=other)
        last = FOLDER | {"from": 200, "total": 201, "entries": [FILE]}
        replies = list(map(answer, (first, last, START, END)))
        with patch.object(subprocess, "run", side_effect=replies) as run:
            self.assertEqual(transfer.export_files(self.source, only=[PATH]),
                             [{"path": PATH, "text": FIRST + LAST}])
        self.assertEqual(run.call_args_list[1].args[0][-1], "from=200")
        for change in ({"from": 199}, {"from": 201}, dict(total=202), dict(next=200),
                       dict(entries=[]), dict(entries=[other[0]]), dict(folder="Elsewhere")):
            with self.subTest(change=change), patch.object(
                    subprocess, "run", side_effect=[answer(first), answer(last | change)]):
                with self.assertRaises(ValueError):
                    transfer.export_files(self.source, only=[PATH])

    def test_size_is_checked_in_bytes_before_any_destination_action(self):
        rows = [{"path": "Ready", "text": "First"}, {"path": "Too large", "text": "🌊" * 65537}]
        with patch.object(subprocess, "run") as run:
            with self.assertRaisesRegex(ValueError, "256 KiB"):
                transfer.restore_files(self.source, rows)
            run.assert_not_called()

    def test_retry_reads_all_pages_and_never_replaces_existing_content(self):
        rows = [{"path": PATH, "text": FIRST + LAST}]
        root = {"folder": "", "from": 0, "total": 1, "next": None,
                "entries": [dict(name="Survey", path="Survey", kind="folder")]}
        nested = FOLDER | dict(entries=[FILE], total=1)
        tree = list(map(answer, (root, nested, START, END)))
        with patch.object(subprocess, "run", side_effect=tree + tree) as run:
            transfer.restore_files(self.source, rows)
        self.assertTrue(all(call.args[0][5] in ("files#list", "files#read-text")
                            for call in run.call_args_list))
        with patch.object(subprocess, "run", side_effect=tree):
            with self.assertRaisesRegex(ValueError, "Nothing replaced"):
                transfer.restore_files(self.source, [{"path": PATH, "text": FIRST}])

    def test_partial_destination_creates_only_the_missing_file(self):
        existing = dict(name="Brief.md", path="Brief.md", kind="file", size=4)
        missing = dict(name="Plan.txt", path="Plan.txt", kind="file", size=7)
        before = {"folder": "", "from": 0, "total": 1, "next": None, "entries": [existing]}
        after = before | dict(total=2, entries=[existing, missing])
        brief = {"file": "Brief.md", "text": "Hi\r\n", "size": 4, "from": 0, "next": None}
        plan = {"file": "Plan.txt", "text": "Café  ", "size": 7, "from": 0, "next": None}
        write = {"status": "ok", "steps": [{"status": "ok", "path": "files#write-file",
                                            "result": {"path": "Plan.txt", "replaced": False}}]}
        written = subprocess.CompletedProcess([], 0, json.dumps(write).encode())
        replies = [answer(before), answer(brief), written,
                   answer(after), answer(plan), answer(after), answer(brief), answer(plan)]
        with patch.object(subprocess, "run", side_effect=replies) as run:
            transfer.restore_files(self.source, [
                {"path": "Brief.md", "text": "Hi\r\n"}, {"path": "Plan.txt", "text": "Café  "}])
        writes = [json.loads(call.kwargs["input"]) for call in run.call_args_list if call.kwargs["input"]]
        self.assertEqual(writes, [[{"path": "files#write-file", "args": {
            "name": "Plan.txt", "folder": "", "text": "Café  ", "replace": False}}]])

    def test_rejects_unrelated_or_unsupported_tree_before_any_body_read(self):
        keep = dict(name="A", path="A", kind="file", size=2, changed=3, id="a")
        other = dict(name="Other", path="Other", kind="file", size=2, changed=5, id="other")
        sub = dict(name="Survey", path="Survey", kind="folder")
        rows = [{"path": "A", "text": "ok"}, {"path": PATH, "text": FIRST + LAST}]
        for listing in ([root(keep, other)], [root(keep, other | dict(kind="folder", size=None))],
                        [root(keep, sub), FOLDER], [root(keep | dict(size=3))],
                        [root(keep | dict(kind="symlink"))], [root(keep | dict(changed=False))]):
            with self.subTest(listing=listing), patch.object(
                    subprocess, "run", side_effect=list(map(answer, listing))) as run:
                with self.assertRaises(ValueError):
                    transfer.restore_files(self.source, rows)
                self.assertEqual([c.args[0][5] for c in run.call_args_list], ["files#list"] * len(listing))

    def test_unrelated_file_appearing_after_creation_or_at_final_readback(self):
        keep = dict(name="A", path="A", kind="file", size=2, id="a", changed=1)
        other = dict(name="Other", path="Other", kind="file", size=7)
        created = {"status": "ok", "steps": [{"status": "ok", "path": "files#write-file",
                                              "result": {"path": "A", "replaced": False}}]}
        write = subprocess.CompletedProcess([], 0, json.dumps(created).encode())
        text = {"file": "A", "size": 2, "text": "ok", "from": 0, "next": None, "id": "a", "changed": 1}
        for check in ([], [answer(root(keep)), answer(text)]):
            replies = [answer(root()), write, *check, answer(root(keep, other))]
            with patch.object(subprocess, "run", side_effect=replies) as run:
                with self.assertRaisesRegex(ValueError, "Destination"):
                    transfer.restore_files(self.source, [{"path": "A", "text": "ok"}])
                self.assertEqual(run.call_args_list[-1].args[0][5], "files#list")
                reads = [c.args[0][-1] for c in run.call_args_list if c.args[0][5] == "files#read-text"]
                self.assertEqual(reads, ['file="A"'] if check else [])

    def test_same_name_replacement_at_final_verification_is_not_read(self):
        keep = dict(name="A", path="A", kind="file", size=2, id="a", changed=1)
        text = {"file": "A", "size": 2, "text": "ok", "from": 0, "next": None, "id": "a", "changed": 1}
        for change in (dict(id="other"), dict(changed=2), dict(kind="folder", size=None)):
            replies = [answer(root(keep)), answer(text), answer(root(keep | change))]
            with self.subTest(change=change), patch.object(subprocess, "run", side_effect=replies) as run:
                with self.assertRaises(ValueError):
                    transfer.restore_files(self.source, [{"path": "A", "text": "ok"}])
                self.assertEqual([c.args[0][5] for c in run.call_args_list],
                                 ["files#list", "files#read-text", "files#list"])


class NativeCollections(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.addCleanup(os.umask, os.umask(0o077))
        self.file = Path(scratch.name) / "review.json"
        self.source = str(uuid4())
        self.dest = str(uuid4())
        self.owner = answer({"workspaces": [dict(id=self.source, role="owner", kept_here=True)]})

    @staticmethod
    def task(n, **changes):
        fields = dict(number=n, title=f"Confirm tide table for berth {n}", done=False, notes="",
                      status={"variant": "backlog"}, priority={"variant": "none"}, due=None, at=None,
                      remind=None, assignee=None, contact=None, assigned_by=None, assigned_at=None,
                      assignment_generation=None, resume_after_run=None, labels={"count": 0}, project=None,
                      estimate=None, parent=None, attachments={"count": 0, "items": []}, origin=None,
                      url=None, work=None, handoff=None, attempts={"count": 0}, waiting_for="",
                      waiting_until=None, waiting_on="", related={"count": 0})
        return dict(item=f"tl:so.tilo.tasks:t{n}", fields=fields | changes)

    @staticmethod
    def note(n, **changes):
        fields = dict(title=f"Passage {n}", body="Wait for slack water", parent=None, pinned=False,
                      images={"count": 0}, archived=False, tags={"count": 0}, reactions={"count": 0},
                      reacted="", source="", origin="", by="", service="", page="", created="",
                      updated="", chosen="", chosen_count=0)
        return dict(item=f"tl:so.tilo.notes:n{n}", fields=fields | changes)

    @staticmethod
    def listing(kind, *notes, **page):
        app = "so.tilo." + kind
        root = "Notebook" if kind == "notes" else "Tasks"
        rows = [dict(id=f"tl:{app}:root", path=app + "/root", reads=True, kind=f"tl.{app}.{root}")]
        rows.extend(dict(id=f"tl:{app}:n{n}", path=f"{app}/n{n}", reads=True, kind=f"tl.{app}.Note")
                    for n in notes)
        return subprocess.CompletedProcess([], 0, json.dumps(dict(rows=rows, **page)).encode())

    @staticmethod
    def page(kind, items, **extra):
        page = dict(items=items, count=len(items), **extra)
        empty = dict(count=0, items=[])
        fields = (dict(notes=page, notice="", tags=empty) if kind == "notes" else
                  dict(items=page, numbers=26, projects=empty, origins=empty))
        return dict(item=f"tl:so.tilo.{kind}:root", fields=fields)

    @staticmethod
    def read(record):
        return subprocess.CompletedProcess([], 0, json.dumps({"fields": record}).encode())

    def source_command(self, operation, kind):
        return patch.object(sys, "argv", ["transfer.py", operation, kind, self.source,
                                          str(self.file), "--native-source"])

    def test_single_page_must_match_the_listed_root_and_app(self):
        item = self.task(1)
        for record in (self.page("tasks", [item]) | {"item": "tl:so.tilo.tasks:other"},
                       self.page("tasks", [item | {"item": "tl:so.tilo.notes:n1"}]),
                       self.page("tasks", [item]) | {"truncated": True}):
            replies = [self.listing("tasks"), self.read(record)]
            with self.subTest(root=record["item"]), patch.object(subprocess, "run", side_effect=replies):
                with self.assertRaises(ValueError):
                    transfer.snapshot(self.source, "tasks", True)

    def test_overlapping_listing_and_missing_listing_cursor_stop_before_read(self):
        for replies in ([self.listing("tasks", next_cursor="two"), self.listing("tasks")],
                        [self.listing("tasks", left=1)]):
            with patch.object(subprocess, "run", side_effect=replies) as run:
                with self.assertRaises(ValueError):
                    transfer.app_listing(self.source, "so.tilo.tasks")
                self.assertEqual(run.call_count, len(replies))

    def test_full_page_without_next_needs_a_confirmed_end(self):
        for size in (25, 50):
            for tail in ([self.task(size + 1)], []):
                replies = [self.listing("tasks")]
                for end in range(25, size + 1, 25):
                    batch = [self.task(i) for i in range(end - 24, end + 1)]
                    more = {"next": batch[-1]["item"]} if end < size else {}
                    page = self.page("tasks", batch, **more)
                    replies.append(self.read(page) if end == 25 else answer(page))
                replies.append(answer(self.page("tasks", tail)))
                with self.subTest(size=size, hidden=bool(tail)), patch.object(
                        subprocess, "run", side_effect=replies) as run:
                    if tail:
                        with self.assertRaisesRegex(ValueError, "Missing collection continuation"):
                            transfer.snapshot(self.source, "tasks", True)
                    else:
                        self.assertEqual(len(transfer.snapshot(self.source, "tasks", True)), size)
                    self.assertEqual(run.call_args.args[0][-3:], [
                        "field=items", f'after="tl:so.tilo.tasks:t{size}"', "limit=1"])

    @staticmethod
    def receipt(path, result, **changes):
        step = dict(path=path, status="ok", result=result)
        return subprocess.CompletedProcess([], 0, json.dumps(
            dict(status="ok", steps=[step]) | changes).encode())

    def test_unpinned_parent_replaced_before_first_readback_stops_child(self):
        rows = [dict(title="Passage 1", body="Wait for slack water"),
                dict(title="Passage 2", body="Dawn", parent=0)]
        other = self.note(2, title="Passage 1")
        replies = [self.listing("notes"), self.read(self.page("notes", [])),
                   self.receipt("so.tilo.notes#new_note", dict(id="n1")),
                   self.listing("notes", 2), self.read(self.page("notes", [other])),
                   answer("# Passage 1\n\nWait for slack water")]
        with patch.object(subprocess, "run", side_effect=replies) as run:
            with self.assertRaisesRegex(ValueError, "Destination records changed"):
                transfer.restore(self.dest, "notes", rows)
            self.assertEqual(sum(c.kwargs.get("input") is not None for c in run.call_args_list), 1)

    def test_child_uses_confirmed_parent_and_pin_survives_retry(self):
        rows = [dict(title="Passage 1", body="Wait for slack water"),
                dict(title="Passage 2", body="Dawn", parent=0, pinned=True)]
        parent = self.note(1)
        child = self.note(2, body="Dawn", parent=dict(id="n1"))
        pinned = self.note(2, body="Dawn", parent=dict(id="n1"), pinned=True)

        def read(*items):
            return [self.listing("notes", *range(1, len(items) + 1)),
                    self.read(self.page("notes", items)),
                    *(answer("# " + item["fields"]["title"] + "\n\n" + item["fields"]["body"])
                      for item in items)]

        create = "so.tilo.notes#new_note"
        replies = [*read(), self.receipt(create, dict(id="n1")), *read(parent),
                   self.receipt(create, dict(id="n2")), *read(parent, child), *read(parent, child),
                   self.receipt("so.tilo.notes/n2#pin", None), *read(parent, pinned), *read(parent, pinned)]
        with patch.object(subprocess, "run", side_effect=replies) as run:
            transfer.restore(self.dest, "notes", rows, writers_paused=True)
            transfer.restore(self.dest, "notes", rows)
            writes = [json.loads(c.kwargs["input"])[0] for c in run.call_args_list if c.kwargs.get("input")]
            self.assertEqual([w["path"] for w in writes], [create, create, "so.tilo.notes/n2#pin"])
            self.assertEqual(writes[1]["args"]["parent"], parent["item"])
            self.assertEqual(run.call_count, len(replies))

    def test_plain_task_batch_binds_all_receipts_even_with_duplicate_titles(self):
        for size in (1, 25, 26, 50, 51):
            rows = [dict(title="Review tide table", done=False) for _ in range(size)]
            made = [dict(id=f"t{i}") for i in range(size)]
            for replace in (False, True):
                items = [self.task(i, title="Review tide table") for i in range(size)]
                if replace:
                    items[-1]["item"] = "tl:so.tilo.tasks:other"
                replies = [self.listing("tasks"), self.read(self.page("tasks", [])),
                           self.receipt("so.tilo.tasks#new_tasks", made), self.listing("tasks")]
                for start in range(0, size + 1, 25):
                    batch = items[start:start + 25]
                    more = {"next": batch[-1]["item"]} if start + 25 < size else {}
                    page = self.page("tasks", batch, **more)
                    replies.append(answer(page) if start else self.read(page))
                with self.subTest(size=size, replace=replace), patch.object(
                        subprocess, "run", side_effect=replies) as run:
                    if replace:
                        with self.assertRaisesRegex(ValueError, "Destination records changed"):
                            transfer.restore(self.dest, "tasks", rows)
                    else:
                        transfer.restore(self.dest, "tasks", rows)
                    self.assertEqual(run.call_count, len(replies))

    def test_reordered_duplicate_titles_stop_before_next_batch(self):
        rows = [dict(title="Check rigging", done=False), dict(title="Check rigging", done=False),
                dict(title="Depart", done=True)]
        items = [self.task(i, title="Check rigging") for i in (2, 1)]
        replies = [self.listing("tasks"), self.read(self.page("tasks", [])),
                   self.receipt("so.tilo.tasks#new_tasks", [dict(id="t1"), dict(id="t2")]),
                   self.listing("tasks"), self.read(self.page("tasks", items))]
        with patch.object(subprocess, "run", side_effect=replies) as run:
            with self.assertRaisesRegex(ValueError, "Destination records changed"):
                transfer.restore(self.dest, "tasks", rows)
            self.assertEqual(sum(c.kwargs.get("input") is not None for c in run.call_args_list), 1)

    def test_uncertain_creation_blocks_further_calls(self):
        path = "so.tilo.tasks#new_tasks"
        rows = [dict(title="Cast off", done=False), dict(title="Return", done=False)]
        pair = [dict(id="t1"), dict(id="t2")]
        step = dict(path=path, status="ok", result=pair)
        for receipt in (self.receipt(path, pair, steps=[]), self.receipt(path, pair, steps=[step, step]),
                        self.receipt(path, pair, steps=[step | dict(status="waiting")]),
                        self.receipt("so.tilo.notes#new_note", pair), self.receipt(path, None),
                        self.receipt(path, pair[:1]), self.receipt(path, [pair[0], pair[0]]),
                        self.receipt(path, [pair[0], dict(id="")])):
            replies = [self.listing("tasks"), self.read(self.page("tasks", [])), receipt]
            with patch.object(subprocess, "run", side_effect=replies) as run:
                with self.assertRaisesRegex(ValueError, "creation unconfirmed"):
                    transfer.restore(self.dest, "tasks", rows)
                self.assertEqual(run.call_count, 3)

    def test_priority_write_keeps_created_identity_through_final_readback(self):
        row = dict(title="Return", done=False, priority="high")
        plain = self.task(1, title="Return")
        def read(items):
            return [self.listing("tasks"), self.read(self.page("tasks", items))]
        for last in (1, 2):
            final = self.task(last, title="Return", priority={"variant": "high"})
            replies = [*read([]), self.receipt("so.tilo.tasks#new_tasks", [dict(id="t1")]),
                       *read([plain]), *read([plain]),
                       self.receipt("so.tilo.tasks/t1#set_priority_high", None), *read([final])]
            with patch.object(subprocess, "run", side_effect=replies) as run:
                if last == 1:
                    transfer.restore(self.dest, "tasks", [row], writers_paused=True)
                else:
                    with self.assertRaisesRegex(ValueError, "Destination records changed"):
                        transfer.restore(self.dest, "tasks", [row], writers_paused=True)
                self.assertEqual(run.call_count, len(replies))

    def test_replaced_first_page_stops_priority_before_writing(self):
        first = self.task(1)
        second = self.task(2)
        def read(items):
            return [self.listing("tasks"), self.read(self.page("tasks", items))]
        made = self.receipt("so.tilo.tasks#new_tasks", [dict(id="t2")])
        rows = [dict(title=x["fields"]["title"], done=False) for x in (first, second)]
        rows[-1]["priority"] = "high"
        replaced = first | {"item": "tl:so.tilo.tasks:t3"}
        for immediate in (True, False):
            replies = [*read([first]), made]
            if not immediate:
                replies.extend(read([first, second]))
            replies.extend(read([replaced, second]))
            with self.subTest(immediate=immediate), patch.object(subprocess, "run", side_effect=replies) as run:
                with self.assertRaisesRegex(ValueError, "Destination records changed"):
                    transfer.restore(self.dest, "tasks", rows, writers_paused=True)
                self.assertEqual(sum(c.kwargs.get("input") is not None for c in run.call_args_list), 1)

    def test_page_count_is_not_collection_count_on_either_side(self):
        first = self.page("tasks", [self.task(i) for i in range(1, 26)], next="tl:so.tilo.tasks:t25")
        last = self.page("tasks", [self.task(26, title="Sail to Læsø", priority={"variant": "high"})])
        replies = [self.listing("tasks"), self.read(first), answer(last)]
        with self.source_command("export", "tasks"), patch.object(
                subprocess, "run", side_effect=[self.owner, *replies, *replies]) as run:
            transfer.main()
        self.assertEqual([c.args[0][5:] for c in run.call_args_list if "so.tilo.tasks/root#read" in c.args[0]],
                         [["so.tilo.tasks/root#read", "field=items", 'after="tl:so.tilo.tasks:t25"']] * 2)
        rows = json.loads(self.file.read_bytes())["rows"]
        self.assertEqual(len(rows), 26)
        self.assertEqual(rows[-1], dict(title="Sail to Læsø", done=False, priority="high"))
        for count in (25, 26):
            with self.subTest(count=count), patch.object(subprocess, "run", side_effect=replies) as run:
                if count == 25:
                    with self.assertRaisesRegex(ValueError, "Destination has extra"):
                        transfer.restore(self.dest, "tasks", rows[:25])
                else:
                    transfer.restore(self.dest, "tasks", rows)
                self.assertEqual(run.call_count, 3)

    def test_unconfirmed_incomplete_or_repeated_pages_never_publish(self):
        one = self.task(1)
        first = self.page("tasks", [one], next=one["item"])
        valid = self.page("tasks", [self.task(2)])
        cancelled = subprocess.CompletedProcess([], 0, json.dumps(
            dict(status="cancelled", result=valid)).encode())
        for response in (cancelled, answer(self.page("tasks", [one])), answer(self.page("tasks", [])),
                         answer(valid | dict(item="other")),
                         answer(self.page("tasks", [self.task(2)], truncated=True)),
                         answer(self.page("tasks", [self.task(2)], next=one["item"]))):
            replies = [self.owner, self.listing("tasks"), self.read(first), response]
            with self.subTest(response=response), self.source_command("export", "tasks"), patch.object(
                    subprocess, "run", side_effect=replies):
                with self.assertRaises(ValueError):
                    transfer.main()
                self.assertFalse(self.file.exists())

    def test_identical_task_text_cannot_mask_a_replacement_between_reads(self):
        one = self.task(1)
        replies = [self.owner]
        for item in (one, one | {"item": "tl:so.tilo.tasks:t2"}):
            replies.extend([self.listing("tasks"), self.read(self.page("tasks", [item]))])
        with self.source_command("export", "tasks"), patch.object(subprocess, "run", side_effect=replies):
            with self.assertRaisesRegex(ValueError, "Source changed"):
                transfer.main()
        self.assertFalse(self.file.exists())

    def test_inspection_reports_later_attachments_and_embeds_without_copying_them(self):
        attached = dict(count=1, items=[{"file": {"name": "Crew.pdf", "content": "private-content"}}])
        first = self.page("tasks", [self.task(1, estimate=3)], next="tl:so.tilo.tasks:t1")
        last = self.page("tasks", [self.task(2, attachments=attached)])
        picture = self.page("notes", [self.note(1, body="", images={"count": 2})])
        for kind, replies, counts in (
                ("tasks", [self.listing("tasks"), self.read(first), answer(last)], [{}, {"attachments": 1}]),
                ("notes", [self.listing("notes", 1), self.read(picture)], [{"images": 2}])):
            with self.subTest(kind=kind), self.source_command("inspect", kind), patch.object(
                    subprocess, "run", side_effect=[self.owner, *replies]):
                with self.assertRaisesRegex(ValueError, "Review the collection manifest"):
                    transfer.main()
            report = json.loads(self.file.read_bytes())
            self.assertTrue(report["retain_entire_collection"])
            self.assertEqual([r["record"] for r in report["unsupported"]], list(range(1, len(counts) + 1)))
            for problem, evidence in zip(report["unsupported"], counts):
                self.assertEqual({k: v for k, v in problem.items() if k not in ("record", "reason")}, evidence)
            self.assertNotIn("Crew.pdf", self.file.read_text())
            self.assertNotIn("private-content", self.file.read_text())
            self.file.unlink()

    def test_note_hierarchy_and_long_body_across_both_kinds_of_pages(self):
        body = "Læsø " * 200 + "⛵"
        preview = dict(text=body[:1000], truncated=True, chars=len(body))
        first = self.page("notes", [self.note(1)], next="tl:so.tilo.notes:n1")
        second = self.page("notes", [self.note(2, body=preview, pinned=True, parent={"id": "n1"})])
        end = {"rows": [dict(id="tl:so.tilo.notes:n2", path="so.tilo.notes/n2",
                             reads=True, kind="tl.so.tilo.notes.Note")]}
        replies = [self.listing("notes", 1, next_cursor="page-two", left=1),
                   subprocess.CompletedProcess([], 0, json.dumps(end).encode()),
                   self.read(first), answer(second), answer("# Passage 1\n\nWait for slack water"),
                   self.read(self.note(2, body=body)), answer("# Passage 2\n\n" + body)]
        with self.source_command("export", "notes"), patch.object(
                subprocess, "run", side_effect=[self.owner, *replies, *replies]) as run:
            transfer.main()
        calls = [c.args[0][4:] for c in run.call_args_list]
        self.assertIn(["ls", "so.tilo.notes", "--cursor", "page-two"], calls)
        self.assertIn(["do", "so.tilo.notes/root#read", "field=notes", 'after="tl:so.tilo.notes:n1"'], calls)
        self.assertIn(["read", "so.tilo.notes/n2"], calls)
        self.assertEqual(json.loads(self.file.read_bytes())["rows"][1],
                         dict(title="Passage 2", body=body, pinned=True, parent=0))

    def test_partial_note_and_unread_app_leave_an_explicit_report(self):
        preview = dict(text="Harbour", truncated=True, chars=12)
        first = self.read(self.page("notes", [self.note(1, body=preview)]))
        repeat = self.listing("notes", next_cursor="repeat")
        for replies in ([self.listing("notes", 1), first, self.read(self.note(1, body=preview))],
                        [self.listing("notes", 1), first, self.read(self.note(2, body="Harbour wind"))],
                        [self.listing("notes", unread=[{"service": "unavailable"}])],
                        [repeat, repeat]):
            with self.source_command("inspect", "notes"), patch.object(
                    subprocess, "run", side_effect=[self.owner, *replies]):
                with self.assertRaisesRegex(ValueError, "Review the collection manifest"):
                    transfer.main()
            self.assertTrue(json.loads(self.file.read_bytes())["retain_entire_collection"])
            self.assertNotIn("Harbour", self.file.read_text())
            self.file.unlink()

    def test_trimming_would_hide_a_destination_edit_before_a_later_write(self):
        rows = [dict(title="Passage 1", body="Wait for slack water"), dict(title="Return", body="Dawn")]
        padded = self.note(1, body="Wait for slack water  ")
        replies = [self.listing("notes", 1), self.read(self.page("notes", [padded]))]
        with patch.object(subprocess, "run", side_effect=replies) as run:
            with self.assertRaisesRegex(ValueError, "Destination notes record 1.*whitespace"):
                transfer.restore(self.dest, "notes", rows)
            self.assertEqual(run.call_count, 2)

    def test_retry_identifies_a_missing_detail_and_never_applies_it_to_an_existing_record(self):
        for kind, field, target, original, completed in (
                ("tasks", "priority",
                 dict(title="Confirm tide table for berth 1", done=False, priority="urgent"),
                 self.task(1), self.task(1, priority={"variant": "urgent"})),
                ("notes", "pinned", dict(title="Passage 1", body="Wait for slack water", pinned=True),
                 self.note(1), self.note(1, pinned=True))):
            for current in (original, completed):
                replies = [self.listing(kind, 1), self.read(self.page(kind, [current]))]
                if kind == "notes":
                    replies.append(answer("# Passage 1\n\nWait for slack water"))
                with self.subTest(kind=kind, ready=current is completed), patch.object(
                        subprocess, "run", side_effect=replies) as run:
                    if current is original:
                        with self.assertRaisesRegex(ValueError, f"Destination {kind} record 1.*{field}"):
                            transfer.restore(self.dest, kind, [target], writers_paused=True)
                    else:
                        transfer.restore(self.dest, kind, [target])
                    self.assertTrue(all(c.kwargs.get("input") is None for c in run.call_args_list))


class ArchiveOutput(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.folder = Path(scratch.name)
        self.target = self.folder / "out.json"
        self.addCleanup(os.umask, os.umask(0o077))

    def test_each_archive_and_inspection_report_is_published_only_when_complete(self):
        def stop(data, out, **kwargs):
            out.write('{"version":')
            out.flush()
            self.assertFalse(self.target.exists())
            raise InterruptedError

        rows = {"files": [{"path": "Field.txt", "text": "Tide tables"}],
                "notes": [{"title": "Survey", "body": "Arrive at low tide"}],
                "tasks": [{"title": "Check tide tables", "done": False}]}
        for operation in ("inspect", "export"):
            for kind, records in rows.items():
                command = ["transfer.py", operation, kind, str(uuid4()), str(self.target)]
                with self.subTest(operation=operation, kind=kind), patch.object(sys, "argv", command), \
                        patch.object(subprocess, "run", side_effect=AssertionError), \
                        patch.object(transfer, "historical", return_value=records), \
                        patch.object(transfer, "export_files", return_value=records), \
                        patch.object(json, "dump", side_effect=stop):
                    with self.assertRaises(InterruptedError):
                        transfer.main()
                    self.assertEqual(list(self.folder.iterdir()), [])

    def test_interruption_leaves_no_output_or_staging_file(self):
        def interrupt(data, out, **kwargs):
            out.write('{"unfinished":')
            out.flush()
            self.assertFalse(self.target.exists())
            self.assertEqual(os.fstat(out.fileno()).st_mode & 0o777, 0o600)
            raise KeyboardInterrupt

        with patch.object(json, "dump", side_effect=interrupt):
            with self.assertRaises(KeyboardInterrupt):
                transfer.publish(self.target, {"test": 1})
        self.assertEqual(list(self.folder.iterdir()), [])
        for operation in ("fsync", "link"):
            with patch.object(os, operation, side_effect=OSError("interrupted")):
                with self.assertRaises(OSError):
                    transfer.publish(self.target, {"test": 2})
            self.assertEqual(list(self.folder.iterdir()), [])
        transfer.publish(self.target, {"test": 3})
        self.assertEqual(json.loads(self.target.read_bytes()), {"test": 3})

    def test_existing_output_and_symlinks_are_left_alone(self):
        self.target.write_bytes(b"original")
        existing = self.folder / "existing"
        dangling = self.folder / "dangling"
        existing.symlink_to(self.target)
        dangling.symlink_to(self.folder / "missing")
        parent = self.folder / "redirect"
        parent.symlink_to(self.folder, target_is_directory=True)
        for path in (self.target, existing, dangling, parent / "new"):
            with self.subTest(path=path.name), self.assertRaises(OSError):
                transfer.publish(path, {"test": 1})
        self.assertEqual(self.target.read_bytes(), b"original")
        self.assertTrue(existing.is_symlink() and dangling.is_symlink() and parent.is_symlink())
        self.assertEqual(set(self.folder.iterdir()), {self.target, existing, dangling, parent})

    def test_staging_name_replaced_with_a_symlink_is_neither_published_nor_removed(self):
        def replace(data, out, **kwargs):
            out.write("{}")
            staging, = self.folder.iterdir()
            staging.unlink()
            staging.symlink_to(self.folder / "other")

        with patch.object(json, "dump", side_effect=replace):
            with self.assertRaisesRegex(ValueError, "Temporary output changed"):
                transfer.publish(self.target, {})
        remaining, = self.folder.iterdir()
        self.assertTrue(remaining.is_symlink())
        self.assertNotEqual(remaining, self.target)

    def test_directory_sync_error_reports_and_preserves_complete_file(self):
        with patch.object(os, "fsync", side_effect=[None, OSError("directory sync")]):
            with self.assertRaisesRegex(ValueError, "Output complete"):
                transfer.publish(self.target, {"completed": True})
        self.assertEqual(json.loads(self.target.read_bytes()), {"completed": True})
        self.assertEqual(list(self.folder.iterdir()), [self.target])

    def test_simultaneous_writers_have_one_complete_winner(self):
        link = os.link
        ready = threading.Barrier(2, timeout=5)

        def together(*args, **kwargs):
            ready.wait()
            return link(*args, **kwargs)

        def attempt(number):
            try:
                transfer.publish(self.target, {"number": number})
                return number
            except FileExistsError:
                return None

        with patch.object(os, "link", side_effect=together), ThreadPoolExecutor(max_workers=2) as pool:
            results = list(pool.map(attempt, [1, 2]))
        winner, = [number for number in results if number is not None]
        self.assertEqual(json.loads(self.target.read_bytes()), {"number": winner})
        self.assertEqual(self.target.stat().st_mode & 0o777, 0o600)
        self.assertEqual(list(self.folder.iterdir()), [self.target])
