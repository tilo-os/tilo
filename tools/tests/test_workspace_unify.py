#!/usr/bin/env python3
"""The unified workspace keeps every architecture's lines, features and all.

A write resolves one architecture's features only, so it keeps the other architecture's feature
lists. What a package is, its path or its version, is the workspace's whichever architecture
builds it, and cargo refuses a manifest that names one differently for each: the write therefore
reconciles the other architecture's lines to this one's, and `--check` fails, on any architecture
and without resolving anything, while such a table still names a version Cargo.lock does not.
"""
from __future__ import annotations

import contextlib
import importlib.util
import io
import json
from pathlib import Path
import sys
import subprocess
import tempfile
import unittest
from unittest import mock


MODULE_PATH = Path(__file__).parents[1] / "ci" / "workspace_unify.py"
SPEC = importlib.util.spec_from_file_location("workspace_unify", MODULE_PATH)
assert SPEC and SPEC.loader
unify = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(unify)
# The tests stand a fixed answer in for it; the one test of it reads the real one.
PAGE_PACKAGES = unify.page_packages

LOCK = """\
version = 4

[[package]]
name = "accesskit-unix"
version = "0.23.0"

[[package]]
name = "arm-only"
version = "1.5.0"

[[package]]
name = "hickory-proto"
version = "0.26.2"

[[package]]
name = "member"
version = "0.1.0"

[[package]]
name = "serde"
version = "1.0.219"

[[package]]
name = "serde"
version = "2.0.0"
"""


def line(key: str, source: str, features: list[str]) -> str:
    """A dependency line as the tool writes one."""
    listed = ", ".join(json.dumps(feature) for feature in features)
    return f'{json.dumps(key)} = {{ {source}default-features = false, features = [{listed}] }}\n'


MEMBER = line("member", 'path = "../../crates/collab/member", ', ["arm"])
PATCHED = line("accesskit-unix-0_23_0", 'package = "accesskit-unix", path = "../../vendor/accesskit_unix", ', ["tokio"])
HICKORY = line("hickory-proto-0_26_1", 'package = "hickory-proto", version = "^0.26.1", ', ["access-control", "std"])
ARM_ONLY = line("arm-only-1_4_0", 'package = "arm-only", version = "^1.4.0", ', ["std"])
SERDE = line("serde-2_0_0", 'package = "serde", version = "^2.0.0", ', [])
GONE = line("gone-1_0_0", 'package = "gone", version = "^1.0.0", ', [])

# This machine's resolution of the same packages.
MEMBER_HERE = line("member", 'path = "../../crates/collab/member", ', ["here"])
PATCHED_HERE = line("accesskit-unix-0_23_0", 'package = "accesskit-unix", path = "../../vendor/accesskit_unix-new", ', ["x11"])
HICKORY_HERE = line("hickory-proto-0_26_2", 'package = "hickory-proto", version = "^0.26.2", ', ["access-control", "std", "tokio"])
HICKORY_MOVED = line("hickory-proto-0_26_2", 'package = "hickory-proto", version = "^0.26.2", ', ["access-control", "std"])
ARM_ONLY_MOVED = line("arm-only-1_5_0", 'package = "arm-only", version = "^1.5.0", ', ["std"])
SERDE_HERE = line("serde-1_0_219", 'package = "serde", version = "^1.0.219", ', [])


class HostTests(unittest.TestCase):
    def invoke(self, system, arch, mode):
        with mock.patch.object(unify.platform, "system", return_value=system), \
                mock.patch.object(unify, "ARCH", arch), \
                mock.patch.object(sys, "argv", ["workspace_unify.py", mode]):
            return unify.main()

    def test_darwin_checks_both_linux_graphs_without_local_resolution(self):
        for arch in ("arm64", "x86_64"):
            with self.subTest(arch=arch), mock.patch.object(unify.subprocess, "run") as run:
                self.assertEqual(self.invoke("Darwin", arch, "--check"), 0)
                run.assert_called_once_with(
                    ["t", "test", "workspace-unify-x86_64", "workspace-unify-aarch64"],
                    cwd=unify.ROOT, check=True)

    def test_darwin_writes_in_sequence_and_requires_final_agreement(self):
        for failure in (FileNotFoundError(), subprocess.CalledProcessError(1, "t")):
            with mock.patch.object(unify.subprocess, "run", side_effect=[None, None, failure]) as run, \
                    contextlib.redirect_stderr(io.StringIO()):
                self.assertNotEqual(self.invoke("Darwin", "arm64", "--write"), 0)
                self.assertEqual([call.args[0] for call in run.call_args_list], [
                    ["t", "fix", "workspace-unify-x86_64"],
                    ["t", "fix", "workspace-unify-aarch64"],
                    ["t", "test", "workspace-unify-x86_64", "workspace-unify-aarch64"],
                ])

    def test_linux_uses_local_tables_and_unknown_hosts_fail_closed(self):
        with mock.patch.object(unify, "stale", return_value=[("other", "stale")]) as stale, \
                mock.patch.object(unify.subprocess, "run") as run, contextlib.redirect_stderr(io.StringIO()):
            for arch in ("x86_64", "aarch64"):
                self.assertEqual(self.invoke("Linux", arch, "--check"), 1)
            self.assertEqual(stale.call_count, 2)
            for system, arch in (("Linux", "riscv64"), ("Darwin", "unknown"), ("Other", "x86_64")):
                with self.assertRaises(SystemExit) as error:
                    self.invoke(system, arch, "--write")
                self.assertEqual(error.exception.code, 2)
            run.assert_not_called()


class WorkspaceUnifyTests(unittest.TestCase):
    def setUp(self) -> None:
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.manifest = self.root / "tools" / "workspace-unify" / "Cargo.toml"
        for patcher in (
            mock.patch.object(unify, "ROOT", self.root),
            mock.patch.object(unify, "DIR", self.manifest.parent),
            mock.patch.object(unify, "ARCH", "x86_64"),
            mock.patch.object(unify.platform, "system", return_value="Linux"),
            # No family builds for wasm32 unless a test says so: planning one runs cargo.
            mock.patch.object(unify, "page_packages", return_value=set()),
        ):
            patcher.start()
            self.addCleanup(patcher.stop)
        (self.root / "Cargo.lock").write_text(LOCK)
        self.built = {"member": MEMBER_HERE, "accesskit-unix-0_23_0": PATCHED_HERE,
                      "hickory-proto-0_26_2": HICKORY_HERE, "serde-1_0_219": SERDE_HERE}

    def tables(self, arm: str) -> str:
        """A manifest this tool wrote, its x86_64 tables from the last write there and its aarch64
        tables from the last write on a machine of that architecture."""
        text = unify.HEADER + unify.EMPTY.replace("[features]", 'build = "build.rs"\n\n[features]', 1)
        for arch, lines in (("x86_64", "".join(self.built[key] for key in sorted(self.built))),
                            ("aarch64", arm)):
            for kind in ("dependencies", "build-dependencies"):
                text += f"\n{unify.header(arch, kind)}\n{lines if kind == 'dependencies' else ''}"
        return text

    def write(self, arm: str) -> str:
        with mock.patch.object(unify, "resolved", return_value=(self.built, {})), \
                mock.patch.object(unify, "seeded", return_value=unify.EMPTY):
            return unify.manifest(self.root, self.tables(arm))

    def test_a_write_takes_this_architectures_versions_and_sources_and_keeps_its_features(self) -> None:
        arm = unify.sections(self.write(MEMBER + PATCHED + HICKORY + GONE + ARM_ONLY + SERDE))[
            unify.header("aarch64", "dependencies")]
        self.assertIn(unify.with_features(MEMBER_HERE, '["arm"]'), arm)
        self.assertIn(unify.with_features(PATCHED_HERE, '["tokio"]'), arm)
        self.assertIn(HICKORY_MOVED, arm,
                      "a crate version the lock moved keeps its line, at the version the lock has")
        self.assertIn(ARM_ONLY_MOVED, arm,
                      "a crate this architecture does not build takes the version too")
        self.assertIn(SERDE, arm, "a crate the lock resolves at several versions resolves apart")
        self.assertNotIn(GONE, arm, "a package the workspace no longer has keeps cargo from loading it")

    def test_a_package_named_by_path_is_reached_from_where_the_manifest_is(self) -> None:
        root = unify.ROOT.resolve()
        package = {
            "name": "member",
            "version": "0.1.0",
            "source": None,
            "manifest_path": str(root / "crates" / "collab" / "member" / "Cargo.toml"),
            "targets": [{"crate_types": ["lib"]}],
        }
        written = unify.lines({"member 0.1.0": package}, {"member 0.1.0"}, root, lambda *_: ["arm"])
        self.assertEqual(written, {"member": MEMBER})
        path = MEMBER.split('path = "')[1].split('"')[0]
        self.assertEqual((unify.DIR.resolve() / path).resolve(), root / "crates" / "collab" / "member")

    def test_the_plan_is_every_package_a_family_that_declares_it_tests(self) -> None:
        # The families declaring this package are resolved together, so each contributes what its
        # whole build selects: its `packages`, or every member its `exclude` leaves. A family that
        # does not declare it contributes nothing, its units being its own.
        t_toml = self.root / "t.toml"
        members = {"a", "b", "c", "d", "e"}
        t_toml.write_text(
            '[[cargo]]\nname = "one"\nunify = "workspace-unify"\npackages = ["a", "b"]\n'
            '[[cargo]]\nname = "two"\nunify = "workspace-unify"\nexclude = ["c", "d"]\n'
            '[[cargo]]\nname = "three"\npackages = ["e"]\n')
        with mock.patch.object(unify, "T_TOML", t_toml):
            self.assertEqual(unify.unified(members), {"a", "b", "e"})
            # A family naming neither selects the whole workspace, as t builds it.
            t_toml.write_text('[[cargo]]\nname = "all"\nunify = "workspace-unify"\n')
            self.assertEqual(unify.unified(members), members)

    def test_a_wasm32_family_is_planned_apart_from_the_host_families(self) -> None:
        # Its packages resolve for wasm32 in tables of their own; in the host plan they would give
        # host libraries the features only the page's build asks.
        t_toml = self.root / "t.toml"
        t_toml.write_text(
            '[[cargo]]\nname = "host"\nunify = "workspace-unify"\npackages = ["a"]\n'
            '[[cargo]]\nname = "page"\nunify = "workspace-unify"\n'
            'args = ["--target", "wasm32-unknown-unknown"]\npackages = ["b"]\n')
        with mock.patch.object(unify, "T_TOML", t_toml):
            self.assertEqual(unify.unified({"a", "b"}), {"a"})
            self.assertEqual(PAGE_PACKAGES(), {"b"})

    def test_an_x86_64_write_plans_the_wasm32_tables(self) -> None:
        page = line("member", 'path = "../../crates/collab/member", ', ["page"])
        macro = line("serde-1_0_219", 'package = "serde", version = "^1.0.219", ', ["derive"])
        with mock.patch.object(unify, "page_packages", return_value={"member"}), \
                mock.patch.object(unify, "resolved_wasm",
                                  return_value=({"member": page}, {"serde-1_0_219": macro})):
            tables = unify.sections(self.write(MEMBER))
        self.assertEqual(tables[unify.header(unify.WASM, "dependencies")], page)
        self.assertEqual(tables[unify.header(unify.WASM, "build-dependencies")], macro)
        self.assertEqual(tables[unify.header("x86_64", "dependencies")],
                         "".join(self.built[key] for key in sorted(self.built)))

    def test_another_architecture_keeps_the_wasm32_tables_it_does_not_plan(self) -> None:
        # Their host side is x86_64's: aarch64 keeps their features and takes only what a package
        # is, its path or version, from its own resolution.
        page = line("member", 'path = "../../crates/collab/member", ', ["page"])
        current = self.tables(MEMBER) + f"\n{unify.header(unify.WASM, 'dependencies')}\n{page}"
        with mock.patch.object(unify, "ARCH", "aarch64"), \
                mock.patch.object(unify, "page_packages", return_value={"member"}), \
                mock.patch.object(unify, "resolved_wasm") as planned, \
                mock.patch.object(unify, "resolved", return_value=(self.built, {})), \
                mock.patch.object(unify, "seeded", return_value=unify.EMPTY):
            tables = unify.sections(unify.manifest(self.root, current))
        planned.assert_not_called()
        self.assertEqual(tables[unify.header(unify.WASM, "dependencies")],
                         unify.with_features(MEMBER_HERE, '["page"]'))

    def test_check_names_the_architecture_whose_table_the_lock_moved(self) -> None:
        problems = unify.stale(self.root, self.tables(MEMBER + PATCHED + HICKORY + GONE + ARM_ONLY + SERDE))
        self.assertEqual(problems, [
            ("aarch64", "names hickory-proto 0.26.1, which Cargo.lock no longer resolves (0.26.2)"),
            ("aarch64", "names gone, which the workspace no longer has"),
            ("aarch64", "names arm-only 1.4.0, which Cargo.lock no longer resolves (1.5.0)"),
        ])

    def test_a_table_consistent_with_the_lock_passes_the_check(self) -> None:
        arm = unify.with_features(HICKORY_HERE, '["access-control", "std"]') + ARM_ONLY_MOVED
        self.assertEqual(unify.stale(self.root, self.tables(MEMBER + PATCHED + arm + SERDE)), [])

    def test_check_fails_before_it_resolves_anything(self) -> None:
        self.manifest.parent.mkdir(parents=True, exist_ok=True)
        self.manifest.write_text(self.tables(HICKORY))
        with mock.patch.object(unify, "resolved") as resolved, \
                mock.patch.object(sys, "argv", ["workspace_unify.py", "--check"]), \
                contextlib.redirect_stderr(stderr := io.StringIO()):
            self.assertEqual(unify.main(), 1)
        self.assertIn("aarch64 table names hickory-proto 0.26.1", stderr.getvalue())
        resolved.assert_not_called()

    def test_a_write_still_writes_this_architecture_so_the_two_converge(self) -> None:
        self.manifest.parent.mkdir(parents=True, exist_ok=True)
        self.manifest.write_text(self.tables(HICKORY))
        with mock.patch.object(unify, "resolved", return_value=(self.built, {})), \
                mock.patch.object(unify, "seeded", return_value=unify.EMPTY), \
                mock.patch.object(unify, "members", return_value=set()), \
                mock.patch.object(unify.subprocess, "run"), \
                mock.patch.object(sys, "argv", ["workspace_unify.py", "--write"]):
            self.assertEqual(unify.main(), 0)
        self.assertIn(unify.with_features(HICKORY_HERE, '["access-control", "std"]'),
                      self.manifest.read_text())


if __name__ == "__main__":
    unittest.main()
