#!/usr/bin/env python3
"""Guard where the encrypted install takes its image from, and in what order."""

from pathlib import Path
import subprocess
import tempfile
import unittest


INSTALL = (Path(__file__).resolve().parents[1] / "usr/libexec/tilo-install").read_text()


class InstallSourceTest(unittest.TestCase):
    def test_the_source_follows_the_reviewed_preparation(self):
        preflight = INSTALL.index("validate_disk_identity\n\nif [ \"$GUIDED_ALONGSIDE\"", INSTALL.index("if [ \"$PREFLIGHT_ALONGSIDE\""))
        guided = INSTALL.index('GUIDED_RESULT="$("$GUIDED_PARTITION"')
        prepare = INSTALL.index('PREP="$("$DISK_ENCRYPT" prepare-partition')
        source = INSTALL.index('  select_install_source\n', prepare)
        install = INSTALL.index('  bootc_install_to \\\n', source)
        self.assertLess(preflight, guided)
        self.assertLess(guided, prepare)
        self.assertLess(prepare, source)
        self.assertLess(source, install)
        selection = INSTALL.split('select_install_source() {', 1)[1].split('\n}', 1)[0]
        self.assertIn('validate_disk_identity', selection)

    def test_untrusted_media_stop_before_the_first_disk_change(self):
        # Run the backend through its first disk boundary in an isolated tree.
        start = INSTALL.index("OFFLINE_TARGET=0")
        stop = INSTALL.index('GUIDED_RESULT="$(')
        before = INSTALL[start:stop].split("validate_disk_identity\n", 1)[0]
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            marker = root / "unverified-vm-install"
            target = root / "target-oci"
            source = before.replace("/usr/share/tilo/unverified-vm-install", str(marker))
            pin = root / "installer-target.json"
            source = source.replace("/usr/share/tilo/installer-target.json", str(pin))
            source = source.replace("/var/lib/tilo-installer/target-oci", str(target))
            source = source.replace("/dev/virtio-ports/org.tilo.vm-install-proof", str(root / "absent"))
            source = source.replace("/usr/libexec/tilo-installer-offline-target", "offline_target")
            script = """set -eu
phase() { :; }
die() { echo "$*" >&2; exit 1; }
offline_target() { return 1; }
""" + source + "echo disk-boundary"
            def check():
                return subprocess.run(["bash", "-c", script], text=True, capture_output=True)

            self.assertEqual(check().stdout.strip(), "disk-boundary")
            pin.touch()
            missing = check()
            self.assertIn("failed verification", missing.stderr)
            self.assertNotIn("disk-boundary", missing.stdout)
            pin.unlink()
            marker.touch()
            refused = check()
            self.assertEqual(refused.returncode, 1)
            self.assertIn("signed installer", refused.stderr)
            self.assertNotIn("disk-boundary", refused.stdout)
            marker.unlink()
            target.symlink_to(root / "missing")
            refused = check()
            self.assertEqual(refused.returncode, 1)
            self.assertIn("failed verification", refused.stderr)
            self.assertNotIn("disk-boundary", refused.stdout)

    def test_the_booted_image_is_copied_from_its_own_repository(self):
        selection = INSTALL.split('select_install_source() {', 1)[1].split('\n}', 1)[0]
        self.assertIn('BOOTC_SOURCE_ARGS=(--source-booted)', selection)
        self.assertNotIn('copy-to-storage', INSTALL)
        self.assertNotIn('podman run', INSTALL)
        runner = INSTALL.split('bootc_install_to() {', 1)[1].split('\n}', 1)[0]
        self.assertIn('unshare --mount --propagation slave', runner)
        self.assertIn('"${BOOTC[@]}" install to-filesystem "${BOOTC_SOURCE_ARGS[@]}"', runner)
        self.assertIn('--property=PrivateMounts=yes', INSTALL)
        self.assertNotIn('--replace=alongside', INSTALL)

    def test_the_boot_bundle_comes_from_the_installed_image(self):
        promote = INSTALL.split('promote_target_uki() {', 1)[1].split('\n}', 1)[0]
        mount = promote.index('mount_installed_image')
        copy = promote.index('cp -R -- "$INSTALLED_IMAGE_ROOT/boot/tilo-target" "$esp/"')
        unmount = promote.index('unmount_installed_image', copy)
        self.assertLess(mount, copy)
        self.assertLess(copy, unmount)
        mounting = INSTALL.split('mount_installed_image() {', 1)[1].split('\n}', 1)[0]
        self.assertIn('bootc internals cfs --repo "$ENC_MNT/composefs" oci mount "$manifest" "$root"', mounting)
        self.assertLess(mounting.index('oci mount'), mounting.index('INSTALLED_IMAGE_ROOT="$root"'))
        self.assertIn('the target must hold exactly one deployment', mounting)

    def test_failure_unmounts_the_installed_image_before_luks_teardown(self):
        cleanup = INSTALL.split('cleanup_encrypted_install() {', 1)[1].split('\n  }', 1)[0]
        self.assertLess(cleanup.index('unmount_installed_image'), cleanup.index('"$DISK_ENCRYPT" teardown'))
        self.assertIn('return 1', cleanup.split('"$DISK_ENCRYPT" teardown', 1)[0])
        # The trap keeps the install's status for the guided-partition cleanup it chains after.
        self.assertIn("trap 'status=$?; cleanup_encrypted_install", INSTALL)
        self.assertIn('validate_partition_identity "$ROOT_PARTITION" "$EXPECT_ROOT_PARTUUID"', INSTALL)
        self.assertIn('prepared EFI mount differs from the reviewed target', INSTALL)


if __name__ == "__main__":
    unittest.main()
