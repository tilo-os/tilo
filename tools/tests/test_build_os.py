"""tools/ci/build-os.sh runs every step of the OS image, the development image and a board's
image, with the commands those steps' scripts take, in an order where each step comes after what
it reads; tools/ci/signin-e2e-builder.sh takes its image and medium from it."""

import json
import platform
import subprocess
import sys
import tempfile
import tomllib
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ARCH = platform.machine()


def dry_run(script, *args):
    with tempfile.TemporaryDirectory() as target:
        result = subprocess.run(
            ["bash", f"tools/ci/{script}", "--target", target, *args, "--dry-run"],
            cwd=ROOT, capture_output=True, text=True, check=True,
        )
        return result.stderr.replace(target, "TARGET")


def board_for(arch):
    for profile in sorted((ROOT / "os/hardware/profiles").glob("*.json")):
        if json.loads(profile.read_text()).get("architecture") == arch:
            return profile.stem
    return None


@unittest.skipUnless(ARCH in ("x86_64", "aarch64"), "the OS builds on x86_64 or aarch64")
class BuildOsTests(unittest.TestCase):
    def assert_in_order(self, output, commands):
        at = 0
        for command in commands:
            found = output.find(command, at)
            self.assertNotEqual(found, -1, f"{command!r} missing or out of order")
            at = found + len(command)

    def os_image_commands(self):
        plan = tomllib.loads((ROOT / "os/image/layers.toml").read_text())
        commands = [
            "bash os/dev/cache-github-assets.sh",
            f"bash tools/ci/publish/rpms-build.sh {ARCH} /target/publish/rpms/{ARCH}",
            f"bash os/image/assembler.sh {ARCH} /target/os/{ARCH}/assembler",
            f"bash tools/ci/publish/rpm-snapshot-ref.sh {ARCH} /target/publish/rpm-snapshot/{ARCH}",
            f"bash os/image/build-layer.sh base {ARCH} /target/os/{ARCH}/base",
        ]
        images = [image for image in plan["image"] if not image.get("extension")]
        image = "bash os/image/build-layer.sh image {name} %s /target/os/%s/{name}" % (ARCH, ARCH)
        commands += [image.format(name=i["name"]) for i in images if not i.get("given")]
        commands += [
            f"bash os/image/compile.sh /target/os/{ARCH}/compiled",
            f"bash os/image/compile.sh --chromium /target/os/{ARCH}/chromium",
            f"bash os/image/compile.sh --apps /target/os/{ARCH}/compiled /target/os/{ARCH}/compiled-apps",
            f"bash os/image/compile.sh --image /target/os/{ARCH}/compiled /target/os/{ARCH}/compiled-image",
        ]
        # The images given the compiled tree (the apps' packing) after the compile.
        commands += [image.format(name=i["name"]) for i in images if i.get("given")]
        commands += [
            f"bash os/image/build-layer.sh layer {layer['name']} {ARCH} /target/os/{ARCH}/layers/{layer['name']}"
            for layer in plan["layer"]
        ]
        commands.append(f"bash os/image/build-layer.sh compose {ARCH} /target/os/{ARCH}/image")
        return commands

    def test_board_runs_the_image_dev_image_and_board_steps(self):
        board = board_for(ARCH)
        if board is None:
            self.skipTest(f"no board on {ARCH}")
        output = dry_run("build-os.sh", "board", board)
        runtimes = subprocess.run(
            ["bash", "tools/release/local-model-runtime.sh", "ids"],
            cwd=ROOT, capture_output=True, text=True, check=True,
        ).stdout.split()
        self.assert_in_order(output, self.os_image_commands() + [
            f"bash os/image/compile.sh --dev /target/os/{ARCH}/compiled-dev",
            f"bash tools/ci/publish/env-runtime.sh tree {ARCH} /target/publish/rpm-snapshot/{ARCH} "
            f"/target/publish/rpms/{ARCH} /target/publish/env-runtime/dev-trees",
            f"bash tools/ci/publish/env-runtime.sh dev {ARCH} /target/publish/env-runtime/dev-trees "
            f"/target/os/{ARCH}/compiled /target/publish/env-runtime/dev/{ARCH}",
            "bash tools/release/local-model-catalog.sh compiler /target/model-catalog/bin",
            *[
                f"bash tools/release/local-model-runtime.sh build {id} /target/local-model-runtimes/{id}"
                for id in runtimes if id.endswith(f"-{ARCH}")
            ],
            f"bash tools/release/local-model-catalog.sh dev {ARCH} "
            f"/target/model-catalog/bin/tilo-model-catalog /target/model-catalog/dev/{ARCH}",
            f"bash tools/ci/publish/os-image.sh dev {ARCH} /target/os/{ARCH}/image "
            f"/target/publish/os-dev/{ARCH} /target/os/{ARCH}/compiled-dev",
            f"bash tools/ci/publish/os-image.sh board {board} /target/publish/os-dev/{ARCH} "
            f"/target/publish/os-board/{board}",
        ])
        for id in runtimes:
            if not id.endswith(f"-{ARCH}"):
                self.assertNotIn(f"local-model-runtime.sh build {id} ", output)
        # Each step once, though the board needs the image twice over.
        self.assertEqual(output.count(f"compose {ARCH} "), 1)

    def test_a_board_of_another_architecture_is_refused(self):
        other = board_for("x86_64" if ARCH == "aarch64" else "aarch64")
        if other is None:
            self.skipTest("no board of the other architecture")
        with tempfile.TemporaryDirectory() as target:
            result = subprocess.run(
                ["bash", "tools/ci/build-os.sh", "--target", target, "--dry-run", "image", "board", other],
                cwd=ROOT, capture_output=True, text=True,
            )
        self.assertEqual(result.returncode, 2)
        self.assertIn(f"the {other} image builds on", result.stderr)
        self.assertNotIn("podman ", result.stderr)

    def test_unknown_board_stops_before_creating_the_build_directory(self):
        with tempfile.TemporaryDirectory() as work:
            target = Path(work) / "build"
            result = subprocess.run(
                ["bash", "tools/ci/build-os.sh", "--target", target, "--dry-run",
                 "image", "board", "missing-board"],
                cwd=ROOT, capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, 2)
            self.assertIn("unsupported hardware profile: missing-board", result.stderr)
            self.assertFalse(target.exists())

    def test_private_export_only_reaches_the_selected_board(self):
        board = "x1e80100-dell-latitude-7455"
        profile = json.loads((ROOT / f"os/hardware/profiles/{board}.json").read_text())
        with tempfile.TemporaryDirectory(prefix="private export ") as directory:
            root = Path(directory)
            drivers = root / "drivers"
            drivers.mkdir()
            for name in profile["firmware"]:
                (drivers / name).write_bytes(name.encode())
            subprocess.run([sys.executable, "os/dev/stage_board_firmware.py", board, drivers,
                            "--output-dir", root], cwd=ROOT, check=True)
            export = root / board

            # Plan the native ARM64 steps on either CI architecture. No containers run.
            def plan(*targets, target=root / "build"):
                return subprocess.run(
                    ["bash", "-c", 'uname() { echo aarch64; }; export -f uname; exec bash "$@"',
                     "arm64", "tools/ci/build-os.sh", "--dry-run", "--target", target,
                     "--firmware-dir", export, *targets],
                    cwd=ROOT, text=True, capture_output=True,
                )

            for kind in ("board", "board-usb"):
                result = plan(kind, board)
                self.assertEqual(result.returncode, 0, result.stderr)
                mounts = [line for line in result.stderr.splitlines() if str(export) in line]
                self.assertEqual(len(mounts), 1)
                self.assertIn(f"{export}:/src/os/hardware/firmware/{board}:ro", mounts[0])
                self.assertIn("os-image.sh board", mounts[0])
            self.assertNotEqual(plan("board", board, "image").returncode, 0)
            self.assertNotEqual(plan("board", board, target=root).returncode, 0)
            other = plan("board-usb", "x1e80100-dell-inspiron-14-plus-7441")
            self.assertIn("another hardware profile", other.stderr)
            (export / "qcvss8380.mbn").write_bytes(b"changed")
            changed = plan("board-usb", board)
            self.assertNotEqual(changed.returncode, 0)
            self.assertIn("SHA-256", changed.stderr)
            self.assertNotIn("podman run", changed.stderr)

    def test_a_local_kernel_reaches_every_layer_that_installs_one(self):
        board = board_for(ARCH)
        if board is None:
            self.skipTest(f"no board on {ARCH}")
        with tempfile.TemporaryDirectory() as layout, \
                tempfile.TemporaryDirectory() as target:
            (Path(layout) / "image.oci.tar").write_bytes(b"")
            result = subprocess.run(
                ["bash", "tools/ci/build-os.sh", "--target", target, "--dry-run",
                 "--kernel-ref", layout, "board", board],
                cwd=ROOT, capture_output=True, text=True, check=True,
            )
        # The assembler steps load it into the one store the layers inside them read and say to
        # install it unsigned; os/image/build-layer.sh kernel_env turns that into KERNEL_RPMS_REF
        # and TILO_KERNEL_TRUST for build-image.sh, which is what the layers really read.
        self.assertIn("oci-archive:/run/tilo-kernel/image.oci.tar", result.stderr)
        self.assertIn(f"-v {layout}:/run/tilo-kernel:ro", result.stderr)
        kernel_steps = result.stderr.count("-e TILO_KERNEL_REF=localhost/tilo-kernel:local")
        self.assertGreaterEqual(kernel_steps, 2, result.stderr)
        self.assertEqual(kernel_steps, result.stderr.count("oci-archive:/run/tilo-kernel/image.oci.tar"),
                         "every step given the local kernel loads it the same way")
        self.assertEqual(kernel_steps,
                         result.stderr.count("-e TILO_KERNEL_TRUST=unsigned"),
                         "every step given the local kernel installs it unsigned")
        # A kernel no registry serves is unsigned, never silently taken for a signed one.
        with tempfile.TemporaryDirectory() as layout, \
                tempfile.TemporaryDirectory() as target:
            (Path(layout) / "image.oci.tar").write_bytes(b"")
            refused = subprocess.run(
                ["bash", "tools/ci/build-os.sh", "--target", target, "--dry-run", "--kernel-trust",
                 "signed", "--kernel-ref", layout, "board", board],
                cwd=ROOT, capture_output=True, text=True,
            )
        self.assertEqual(refused.returncode, 2)
        self.assertIn("a local kernel is taken unsigned", refused.stderr)

    def test_a_named_kernel_is_what_the_layers_install(self):
        # The value build-os.sh passes (TILO_KERNEL_REF) must be the one build-image.sh reads
        # (KERNEL_RPMS_REF): a run that named a kernel but installed the pin would boot-check
        # something other than what it built, and its log would still say it succeeded.
        digest = "sha256:" + "a" * 64
        cases = {
            "": "",
            "localhost/tilo-kernel:local": "localhost/tilo-kernel:local unsigned",
            f"registry.tilo.so/tilo/tilo-kernel@{digest}": f"registry.tilo.so/tilo/tilo-kernel@{digest} signed",
        }
        for named, want in cases.items():
            result = subprocess.run(
                ["bash", "-c", 'unset KERNEL_RPMS_REF TILO_KERNEL_TRUST; . os/image/kernel-env.sh; '
                 f'TILO_KERNEL_REF={named}; kernel_env; '
                 'printf "%s %s\\n" "${KERNEL_RPMS_REF:-}" "${TILO_KERNEL_TRUST:-}"'],
                cwd=ROOT, capture_output=True, text=True, check=True,
            )
            self.assertEqual(result.stdout.strip(), want, f"TILO_KERNEL_REF={named!r}")

    def test_a_kernel_ref_that_is_no_layout_or_digest_is_refused(self):
        with tempfile.TemporaryDirectory() as target:
            result = subprocess.run(
                ["bash", "tools/ci/build-os.sh", "--target", target, "--dry-run",
                 "--kernel-ref", "/nonexistent", "image"],
                cwd=ROOT, capture_output=True, text=True,
            )
        self.assertEqual(result.returncode, 2)
        self.assertIn("neither a registry tilo-kernel@sha256: digest", result.stderr)

    def test_signin_e2e_takes_the_image_and_medium_from_build_os(self):
        with tempfile.TemporaryDirectory() as out:
            output = dry_run("signin-e2e-builder.sh", "--out", out)
        self.assert_in_order(output, self.os_image_commands() + [
            "build-os: tilo-vm",
            "bash tools/ci/medium-in-worker-vm.sh",
            "bash tools/ci/signin-e2e.sh /target/publish/dev-installer-medium/",
        ])
        self.assertNotIn("os-image.sh dev", output)
        # One definition of each step: the sign-in script builds nothing itself.
        script = (ROOT / "tools/ci/signin-e2e-builder.sh").read_text()
        for step in ("build-layer.sh", "compile.sh", "rpms-build.sh", "medium-in-worker-vm.sh"):
            self.assertNotIn(step, script.split("set -euo pipefail", 1)[1])


if __name__ == "__main__":
    unittest.main()
