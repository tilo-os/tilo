"""Exercise the finished image's dependency check with a temporary RPM payload."""

import contextlib
import importlib.util
import io
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("image_smoke", ROOT / "tools/ci/image_smoke.py")
image_smoke = importlib.util.module_from_spec(spec)
spec.loader.exec_module(image_smoke)


class RuntimeDependencies(unittest.TestCase):
    def test_only_known_build_metadata_may_lack_pkg_config(self):
        with tempfile.TemporaryDirectory() as directory:
            metadata = Path(directory, "pkgconfig", "kmod.pc")
            metadata.parent.mkdir()
            metadata.write_text("Name: kmod\n")
            tool = Path(directory, "kmod")
            tool.write_text("#!/bin/sh\nexit 0\n")
            tool.chmod(0o755)
            package = "kmod-34.2-4.fc44.aarch64"

            def check(requirement="/usr/bin/pkg-config", owner=package, script="", error=False):
                def rpm(args, **kwargs):
                    if args[1] == "-Va":
                        if error:
                            return subprocess.CompletedProcess(args, 1, "", "rpmdb unavailable")
                        output = f"Unsatisfied dependencies:\n    {requirement} is needed by (installed) {owner}\n"
                        return subprocess.CompletedProcess(args, 1, output, "")
                    output = {
                        "-qa": "installed\n" * 100,
                        "-ql": f"{metadata}\n{tool}\n",
                        "-q": script,
                    }[args[1]]
                    return subprocess.CompletedProcess(args, 0, output, "")

                with patch.object(image_smoke, "run", rpm), patch.object(image_smoke, "failures", []):
                    with contextlib.redirect_stdout(io.StringIO()):
                        image_smoke.check_rpm_dependencies()
                    return not image_smoke.failures

            self.assertTrue(check())
            self.assertFalse(check(error=True))
            self.assertFalse(check("libkmod.so.2()(64bit)"))
            self.assertFalse(check("pkgconfig"))
            self.assertFalse(check(owner="kmod-tools-34.2-4.fc44.aarch64"))
            self.assertFalse(check(script="pkg-config --libs kmod"))
            tool.write_text("#!/bin/sh\npkg-config --libs kmod\n")
            self.assertFalse(check())
            tool.write_text("#!/bin/sh\nexit 0\n")
            metadata.unlink()
            self.assertFalse(check())


if __name__ == "__main__":
    unittest.main()
