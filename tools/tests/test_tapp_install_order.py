#!/usr/bin/env python3
"""The `.tapp` ordering tool: a store without a registry installs a package after the packages it
uses, and `--ids` hands a caller each package's id and the runtimes it names in that order, so a
session runs a package only on the runtimes it was built for."""
from pathlib import Path
import contextlib
import io
import sys
import tarfile
import tempfile
import unittest


sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "apps"))
import tapp_install_order  # noqa: E402


MANIFEST = """\
[package]
id = "{id}"
version = "0.1.0"
runtime = "{runtime}"

[entrypoint]
bin = "bin/tilolang-process"
runtime = "{entrypoint}"
"""


def tapp(dir: Path, name: str, text: str) -> Path:
    path = dir / f"{name}.tapp"
    with tarfile.open(path, "w") as archive:
        data = text.encode()
        info = tarfile.TarInfo("manifest.toml")
        info.size = len(data)
        archive.addfile(info, io.BytesIO(data))
    return path


def declared(package: str, runtime: str, entrypoint: str = "") -> str:
    return MANIFEST.format(id=package, runtime=runtime, entrypoint=entrypoint)


class TappInstallOrder(unittest.TestCase):
    def test_a_package_installs_after_the_packages_it_uses(self):
        with tempfile.TemporaryDirectory() as dir:
            dir = Path(dir)
            tapp(dir, "a", declared("so.tilo.a", "", "tilolang/one") + '\n[uses]\n"so.tilo.b" = 1\n')
            tapp(dir, "b", declared("so.tilo.b", "", "tilolang/one") + '\n[uses]\n"so.tilo.c" = 1\n')
            tapp(dir, "c", declared("so.tilo.c", "", "tilolang/one"))
            order = tapp_install_order.install_order(
                sorted(str(path) for path in dir.iterdir()),
                {str(path): tapp_install_order.manifest_of(str(path)) for path in dir.iterdir()},
            )
            self.assertEqual(
                [Path(path).name for path in order], ["c.tapp", "b.tapp", "a.tapp"]
            )

    def test_ids_name_each_package_and_the_runtimes_it_declares(self):
        with tempfile.TemporaryDirectory() as dir:
            dir = Path(dir)
            one = tapp(dir, "one", declared("so.tilo.one", "tilo-runtime/build", "tilolang/two"))
            two = tapp(dir, "two", declared("so.tilo.two", "tilo-runtime/build"))
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                self.assertEqual(
                    tapp_install_order.main(["--ids", str(one), str(two)]), 0
                )
            self.assertEqual(
                out.getvalue().splitlines(),
                [
                    f"so.tilo.one\ttilo-runtime/build\ttilolang/two\t{one}",
                    f"so.tilo.two\ttilo-runtime/build\t\t{two}",
                ],
            )

    def test_a_file_with_no_manifest_prints_empty_fields(self):
        with tempfile.TemporaryDirectory() as dir:
            path = Path(dir) / "broken.tapp"
            path.write_text("not a package")
            out = io.StringIO()
            with contextlib.redirect_stdout(out):
                self.assertEqual(tapp_install_order.main(["--ids", str(path)]), 0)
            self.assertEqual(out.getvalue().splitlines(), [f"\t\t\t{path}"])


if __name__ == "__main__":
    unittest.main()
