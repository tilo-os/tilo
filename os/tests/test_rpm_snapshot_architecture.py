#!/usr/bin/env python3
"""Exercise the snapshot preflight with a mock OCI runtime, without downloads."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from restart_fixture import restart_fixture


class SnapshotArchitectureTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        scripts = self.root / "os/dev"
        scripts.mkdir(parents=True)
        original = Path(__file__).resolve().parents[1] / "dev/verify-rpm-snapshot-package-set.sh"
        self.script = scripts / original.name
        self.script.write_text(original.read_text())
        self.executable(scripts / "derive-rpm-package-set.py", "#!/bin/sh\nprintf 'example-package\\n'\n")
        self.bin = self.root / "bin"
        self.bin.mkdir()
        self.executable(self.bin / "uname", '#!/bin/sh\nprintf "%s\\n" "$TEST_HOST_ARCH"\n')
        self.executable(self.bin / "runtime", '''#!/bin/sh
set -eu
printf '%s\n' "$1" >> "$TEST_CALLS"
case "$1" in
 create) printf 'test-container\n';;
 image) printf '%s\n' "$TEST_IMAGE_ARCH";;
 cp) printf '%s\n' "${TEST_SNAPSHOT_PACKAGES:-example-package}" > "$3";;
 rm) :;;
 *) exit 2;;
esac
''')

    @staticmethod
    def executable(path, text):
        path.write_text(text)
        path.chmod(0o755)

    def test_only_selection_of_an_existing_snapshot_can_run_on_the_other_cpu(self):
        script = Path(__file__).resolve().parents[2] / "tools/ci/publish/rpms-build.sh"
        self.executable(self.bin / "python3", r"""#!/bin/sh
case "$2" in
  */registry-manifest.py)
    case "$4" in
      *-aarch64) ;;
      *) exit 3 ;;
    esac
    if [ "$TAG_STATUS" = 0 ]; then echo "$TEST_DIGEST"; fi
    exit "$TAG_STATUS" ;;
  *) exec "$TEST_PYTHON" "$@" ;;
esac
""")
        resolved = self.root / "resolved"
        resolved.mkdir()
        (resolved / "image.oci.tar").write_bytes(b"arm snapshot")
        (resolved / "digest").write_text("sha256:" + "b" * 64)
        digest = "sha256:" + "a" * 64

        def run(status, *args):
            out = self.root / f"out-{status}-{len(args)}"
            result = subprocess.run(
                ["bash", script, "aarch64", out, *args], capture_output=True, text=True,
                env=os.environ | {
                    "PATH": f"{self.bin}:{os.environ['PATH']}", "TEST_HOST_ARCH": "x86_64",
                    "TMPDIR": str(self.root), "TEST_PYTHON": sys.executable,
                    "TAG_STATUS": str(status), "TEST_DIGEST": digest,
                },
            )
            return result, out

        selection = ("--ref-only", "--resolved", resolved)
        found, out = run(0, *selection)
        self.assertEqual(found.returncode, 0, found.stderr)
        self.assertEqual((out / "ref").read_text().strip(), f"registry.tilo.so/tilo/rpms@{digest}")
        missing, out = run(1, *selection)
        self.assertEqual(missing.returncode, 0, missing.stderr)
        self.assertEqual((out / "image.oci.tar").read_bytes(), b"arm snapshot")
        unavailable, out = run(3, *selection)
        self.assertNotEqual(unavailable.returncode, 0)
        self.assertIn("could not ask the registry", unavailable.stderr)
        self.assertFalse((out / "image.oci.tar").exists())
        for args in [("--ref-only",), ("--resolved", resolved)]:
            refused, _ = run(0, *args)
            self.assertNotEqual(refused.returncode, 0)
            self.assertIn("built natively", refused.stderr)

    def run_check(self, host, image, manifest=None):
        calls = self.root / "calls"
        environment = os.environ | {
            "PATH": f"{self.bin}:{os.environ['PATH']}",
            "TEST_HOST_ARCH": host, "TEST_IMAGE_ARCH": image,
            "TEST_CALLS": str(calls), "TMPDIR": str(self.root / "scratch"),
            # Point xtrace at source:line so a TimeoutExpired names the blocked step.
            "PS4": "+ ${BASH_SOURCE[0]}:${LINENO}: ",
        }
        if manifest is not None:
            environment["TEST_SNAPSHOT_PACKAGES"] = manifest.rstrip("\n")
        # A hang bound, not a speed check: the script only starts a dozen
        # short processes, which a loaded runner can stretch past 10 s.
        try:
            process = subprocess.run(
                ["bash", "-x", str(self.script), "runtime", "example@sha256:fixture"],
                env=environment, text=True, capture_output=True, timeout=120,
            )
        except subprocess.TimeoutExpired as expired:
            # Runtime call log + bash -x: which child finished, which command hung.
            # communicate() may leave TimeoutExpired stdout/stderr as bytes even
            # when text=True; decode so CI logs stay readable.
            def captured(blob):
                if blob is None:
                    return ""
                if isinstance(blob, bytes):
                    return blob.decode("utf-8", "replace")
                return blob

            reached = calls.read_text().splitlines() if calls.exists() else []
            self.fail(
                "snapshot check stalled after runtime calls "
                f"{reached}; stdout: {captured(expired.stdout)!r}; "
                f"xtrace/stderr: {captured(expired.stderr)!r}"
            )
        return process, calls.read_text().splitlines() if calls.exists() else []

    def test_native_architecture_checks(self):
        with self.subTest(phase="both_matching_architectures_reach_package_check"):
            for host, image in (("x86_64", "amd64"), ("aarch64", "arm64")):
                with self.subTest(host=host):
                    process, calls = self.run_check(host, image)
                    self.assertEqual(process.returncode, 0, process.stderr)
                    self.assertIn("cp", calls)
                    self.assertEqual(calls[-1], "rm")
        restart_fixture(self)
        with self.subTest(phase="wrong_architecture_rejected_before_manifest_read"):
            for host, image in (("x86_64", "arm64"), ("aarch64", "amd64")):
                with self.subTest(host=host):
                    process, calls = self.run_check(host, image)
                    self.assertNotEqual(process.returncode, 0)
                    self.assertIn("does not match native build host", process.stderr)
                    self.assertNotIn("cp", calls)
                    self.assertEqual(calls[-1], "rm")
        restart_fixture(self)
        with self.subTest(phase="unknown_native_architecture_rejected_without_runtime"):
            process, calls = self.run_check("riscv64", "riscv64")
            self.assertEqual(process.returncode, 2)
            self.assertIn("supported native build host", process.stderr)
            self.assertEqual(calls, [])
        restart_fixture(self)
        with self.subTest(phase="wifi_packages_required_in_each_native_snapshot"):
            derive = Path(__file__).resolve().parents[1] / "dev/derive-rpm-package-set.py"
            for host, image in (("x86_64", "amd64"), ("aarch64", "arm64")):
                with self.subTest(host=host):
                    packages = subprocess.check_output(
                        [sys.executable, str(derive), "--arch", host], text=True,
                    ).splitlines()
                    required = {"NetworkManager-wifi", "wireless-regdb"}
                    self.assertTrue(required.issubset(packages))
                    manifest = "\n".join(packages) + "\n"
                    # Feed the real architecture-specific consumer set to the
                    # runtime fixture, then exercise the production stale-snapshot
                    # check independently for each missing wireless dependency.
                    self.executable(
                        self.script.parent / derive.name,
                        "#!/bin/sh\ncat <<'PACKAGES'\n" + manifest + "PACKAGES\n",
                    )
                    process, _ = self.run_check(host, image, manifest)
                    self.assertEqual(process.returncode, 0, process.stderr)
                    for missing in sorted(required):
                        with self.subTest(missing=missing):
                            stale = "\n".join(p for p in packages if p != missing)
                            process, calls = self.run_check(host, image, stale)
                            self.assertNotEqual(process.returncode, 0)
                            self.assertIn("does not match the current Containerfiles", process.stderr)
                            self.assertIn(missing, process.stdout)
                            self.assertEqual(calls[-1], "rm")


if __name__ == "__main__":
    unittest.main()
