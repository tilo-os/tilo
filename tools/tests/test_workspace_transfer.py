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
