"""The apps whose committed catalogue entry a change can leave stale (tools/apps/fleet_fix.py)."""

from __future__ import annotations

import io
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "apps"))
import fleet_fix  # noqa: E402


def write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


class FleetFixTest(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        # base <- middle <- user, with another app beside them that uses none of them.
        write(self.root / "apps/tl/base/app.tl", 'app t.base "Base"\ntype Thing {\n    name: Text\n}\n')
        write(self.root / "apps/tl/middle/app.tl",
              'app t.middle "Middle"\nuse t.base as base\ntype Thing {\n    name: Text\n}\n')
        write(self.root / "apps/tl/user/app.tl",
              'app t.user "User"\nuse t.middle as middle\ntype Thing {\n    name: Text\n}\n')
        write(self.root / "apps/tl/other/app.tl", 'app t.other "Other"\ntype Thing {\n    name: Text\n}\n')
        # A native app: its entry reads its manifest, surface, search words and sources.
        write(self.root / "apps/native/tilo-app.toml", '[package]\nid = "t.native"\n')
        write(self.root / "apps/native/surface.json", '{"resources":[]}')
        write(self.root / "apps/native/search/en.ftl", "search-keywords = native\n")
        write(self.root / "apps/native/src/main.rs", "pub fn run() {}\n")
        # A crate that is no app.
        write(self.root / "apps/not-an-app/src/lib.rs", "pub fn noop() {}\n")
        write(self.root / "crates/lang/tilolang-process/tilo-runtime.toml", '[package]\nplatforms = ["linux"]\n')

    def reached(self, *paths: str) -> list[str]:
        return fleet_fix.reached(self.root, list(paths))

    def test_an_apps_own_change_reaches_itself(self):
        self.assertEqual(self.reached("apps/tl/other/locales/de-DE.ftl"), ["apps/tl/other"])

    def test_a_used_package_reaches_every_app_that_uses_it(self):
        self.assertEqual(
            self.reached("apps/tl/base/app.tl"),
            ["apps/tl/base", "apps/tl/middle", "apps/tl/user"],
        )

    def test_one_package_away_reaches_the_apps_that_use_it(self):
        self.assertEqual(
            self.reached("apps/tl/middle/app.tl"),
            ["apps/tl/middle", "apps/tl/user"],
        )

    def test_a_native_apps_entry_follows_its_own_files(self):
        for path in ("apps/native/tilo-app.toml", "apps/native/surface.json",
                     "apps/native/search/en.ftl", "apps/native/src/main.rs",
                     "apps/native/fleet.json"):
            with self.subTest(path=path):
                self.assertEqual(self.reached(path), ["apps/native"])

    def test_a_crate_that_is_no_app_reaches_nothing(self):
        self.assertEqual(self.reached("apps/not-an-app/src/lib.rs"), [])

    def test_a_crate_outside_apps_reaches_nothing(self):
        self.assertEqual(self.reached("crates/core/fleet-catalogue/src/lib.rs"), [])

    def test_what_every_package_runs_on_reaches_every_app(self):
        self.assertEqual(
            self.reached("crates/lang/tilolang-process/tilo-runtime.toml"),
            ["apps/native", "apps/tl/base", "apps/tl/middle", "apps/tl/other", "apps/tl/user"],
        )

    def test_a_new_app_is_named(self):
        write(self.root / "apps/tl/new/app.tl", 'app t.new "New"\ntype Thing {\n    name: Text\n}\n')
        self.assertEqual(self.reached("apps/tl/new/app.tl"), ["apps/tl/new"])

    def test_an_app_that_stops_declaring_itself_loses_its_entry(self):
        # Its manifest is gone but the entry it committed is not; the app is still named, so
        # the write removes the entry.
        write(self.root / "apps/gone/fleet.json", "{}\n")
        self.assertEqual(self.reached("apps/gone/tilo-app.toml"), ["apps/gone"])

    def test_the_program_prints_a_directory_per_line(self):
        out = io.StringIO()
        with redirect_stdout(out):
            code = fleet_fix.main(["--root", str(self.root), "apps/tl/other/app.tl"])
        self.assertEqual(code, 0)
        self.assertEqual(out.getvalue(), "apps/tl/other\n")


if __name__ == "__main__":
    unittest.main()
