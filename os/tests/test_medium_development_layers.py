"""Exercise the development live medium's own layer application before the installer starts."""
import os
import pathlib
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[2]
SCRIPT = ROOT / "os/dev/tilo-medium-layers.sh"
UNIT = ROOT / "os/dev/tilo-medium-layers.service"
INSTALLER = ROOT / "os/Containerfile.installer"
BUILD = ROOT / "os/dev/build-custom-installer.sh"

# The paths the script runs with on a medium, rewritten to a test root.
CONSTANTS = {
    "dev_key": "{work}/usr/share/tilo/cosign-dev.pub",
    "staged_top_root": "{work}/sysroot",
    "staged_layers": "/etc/tilo/medium-layers",
    "incoming_parent": "{work}/var/lib/tilo-vm",
    "incoming_name": "medium-incoming",
    "device_step": "{work}/device-step",
}


def script(work: pathlib.Path) -> pathlib.Path:
    source = SCRIPT.read_text()
    for name, value in CONSTANTS.items():
        old = next(line for line in source.splitlines() if line.startswith(f"{name}="))
        source = source.replace(old, f"{name}={value.format(work=work)}")
    path = work / "tilo-medium-layers"
    path.write_text(source)
    path.chmod(0o755)
    return path


def medium(work: pathlib.Path) -> pathlib.Path:
    """A composefs-booted live root's partition top, with the staged layer directory."""
    top = work / "sysroot"
    (top / "composefs").mkdir(parents=True)
    (top / "etc/tilo").mkdir(parents=True)
    layers = top / "etc/tilo/medium-layers"
    layers.mkdir(parents=True)
    (layers / "native-runtime-host.tar").write_bytes(b"runtime layer")
    (layers / "native-runtime-host.json").write_bytes(b"{}")
    return top


def device_key(work: pathlib.Path, present: bool) -> None:
    key = work / "usr/share/tilo/cosign-dev.pub"
    if present:
        key.parent.mkdir(parents=True, exist_ok=True)
        key.write_bytes(b"dev key\n")


def record_step(work: pathlib.Path, apply: bool) -> pathlib.Path:
    """A stand-in for `tilo-device-step apply-incoming`, which removes what it applied."""
    step = work / "device-step"
    removal = 'for f in "$dir"/*; do rm -f "$f"; done' if apply else ":"
    step.write_text(
        f"""#!/bin/bash
[[ $1 = apply-incoming ]] || exit 9
while [[ $# -gt 0 ]]; do [[ $1 = --dir ]] && dir=$2; shift; done
printf '%s\\n' "$dir" >> "{work}/step-called"
printf '%s\\n' "$dir"/* >> "{work}/step-saw"
{removal}
"""
    )
    step.chmod(0o755)
    return step


def run(work: pathlib.Path) -> subprocess.CompletedProcess:
    return subprocess.run([str(script(work))], text=True, capture_output=True)


class MediumLayers(unittest.TestCase):
    def test_a_development_medium_applies_a_copy_and_keeps_what_it_was_staged_with(self):
        with tempfile.TemporaryDirectory() as temporary:
            work = pathlib.Path(temporary).resolve()
            medium(work)
            device_key(work, present=True)
            record_step(work, apply=True)
            result = run(work)
            self.assertEqual(result.returncode, 0, result.stderr)
            # The step applied from a private copy under the medium's own state root...
            saw = (work / "step-saw").read_text().splitlines()
            self.assertEqual(
                sorted(pathlib.Path(line).name for line in saw),
                ["native-runtime-host.json", "native-runtime-host.tar"],
            )
            called = (work / "step-called").read_text().strip()
            self.assertTrue(called.endswith("/var/lib/tilo-vm/medium-incoming"), called)
            # ...and the directory the Imager staged is untouched for nothing else to read.
            staged = work / "sysroot/etc/tilo/medium-layers"
            self.assertEqual(
                sorted(p.name for p in staged.iterdir()),
                ["native-runtime-host.json", "native-runtime-host.tar"],
            )
            self.assertFalse((work / "var/lib/tilo-vm/medium-incoming").exists())

    def test_a_medium_that_trusts_no_development_signature_applies_nothing(self):
        with tempfile.TemporaryDirectory() as temporary:
            work = pathlib.Path(temporary).resolve()
            medium(work)
            device_key(work, present=False)
            record_step(work, apply=True)
            result = run(work)
            self.assertEqual(result.returncode, 1, result.stderr)
            self.assertIn("does not trust development signatures", result.stderr)
            self.assertFalse((work / "step-called").exists())

    def test_a_medium_staged_with_no_layers_leaves_its_root_alone(self):
        with tempfile.TemporaryDirectory() as temporary:
            work = pathlib.Path(temporary).resolve()
            medium(work)
            for layer in (work / "sysroot/etc/tilo/medium-layers").iterdir():
                layer.unlink()
            device_key(work, present=True)
            record_step(work, apply=True)
            result = run(work)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertFalse((work / "step-called").exists())

    def test_a_layer_the_step_refuses_fails_the_unit(self):
        with tempfile.TemporaryDirectory() as temporary:
            work = pathlib.Path(temporary).resolve()
            medium(work)
            device_key(work, present=True)
            record_step(work, apply=False)
            result = run(work)
            self.assertEqual(result.returncode, 1, result.stderr)
            self.assertIn("kept layers it did not apply", result.stderr)


class Wiring(unittest.TestCase):
    def test_the_unit_runs_before_the_installer_and_its_daemon_only_on_a_development_medium(self):
        unit = UNIT.read_text()
        self.assertIn("ConditionPathExists=/usr/share/tilo/cosign-dev.pub", unit)
        self.assertIn("ConditionKernelCommandLine=tilo.install", unit)
        self.assertIn("Before=greetd.service tilo-runtime.service", unit)
        self.assertIn("ExecStart=/usr/libexec/tilo-medium-layers", unit)

    def test_the_unit_and_its_script_are_installed_only_with_the_development_key(self):
        build = BUILD.read_text()
        dev = build.index('if [ "${TILO_INSTALLER_DEV_KEY:-0}" = 1 ]; then')
        end = build.index("\nfi\n", dev)
        block = build[dev:end]
        self.assertIn("dev/tilo-medium-layers.sh", block)
        self.assertIn("dev/tilo-medium-layers.service", block)
        self.assertIn('--build-arg "TILO_INSTALLER_DEV_KEY=${TILO_INSTALLER_DEV_KEY:-0}"', build)
        # The installer image enables the unit, and merges its layers, under the same key; a
        # release build asserts that the extension seal is still there instead.
        installer = INSTALLER.read_text()
        branch = installer.index('if [ "$TILO_INSTALLER_DEV_KEY" = 1 ]; then')
        else_branch = installer.index("else", branch)
        self.assertIn("systemctl enable systemd-sysext.service tilo-medium-layers.service",
                      installer[branch:else_branch])
        self.assertIn(
            'test "$(readlink /etc/systemd/system/systemd-sysext.service)" = /dev/null',
            installer[else_branch:installer.index("fi \\", else_branch)],
        )


if __name__ == "__main__":
    unittest.main()
