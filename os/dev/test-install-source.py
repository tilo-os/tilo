#!/usr/bin/env python3
"""Guard where the encrypted install takes its image from, and in what order."""

from pathlib import Path
import subprocess
import tempfile
import unittest


INSTALL = (Path(__file__).resolve().parents[1] / "usr/libexec/tilo-install").read_text()


class InstallSourceTest(unittest.TestCase):
    def test_untrusted_media_stop_before_the_first_disk_change(self):
        # Run the backend through its first disk boundary in an isolated tree.
        start = INSTALL.index("OFFLINE_TARGET=0")
        stop = INSTALL.index('GUIDED_RESULT="$(')
        before, boundary, _ = INSTALL[start:stop].partition("validate_disk_identity\n")
        self.assertTrue(boundary)
        self.assertLess(stop, INSTALL.index('PREP="$("$DISK_ENCRYPT" prepare-partition'))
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
step() { :; }
die() { echo "$*" >&2; exit 1; }
offline_target() {
  case "$1" in
    verify) test -n "$cmdline" ;;
    receipt) echo UPDATE_ORIGIN=fixture ;;
    import) printf "%064d" 1 ;;
  esac
}
podman() { echo "$cmdline"; }
cmdline=$1
""" + source + "echo disk-boundary"
            def check(cmdline=""):
                return subprocess.run(["bash", "-c", script, "preflight", cmdline], text=True, capture_output=True)

            self.assertEqual(check().stdout.strip(), "disk-boundary")
            pin.touch()
            missing = check()
            self.assertIn("failed verification", missing.stderr)
            self.assertNotIn("disk-boundary", missing.stdout)
            base = "root=tilo-auto composefs=" + "a" * 128
            mount = "systemd.mount-extra=LABEL=TILO_BOOT:/boot:ext4:ro,nosuid,nodev,noexec"
            valid = f"{base} {mount}"
            for invalid in (base, f"{valid} {mount}", f"{valid} tilo.install", f"{valid} root=other"):
                refused = check(invalid)
                self.assertNotEqual(refused.returncode, 0)
                self.assertNotIn("disk-boundary", refused.stdout)
            accepted = check(valid)
            self.assertEqual(accepted.returncode, 0, accepted.stderr)
            self.assertEqual(accepted.stdout.strip(), "disk-boundary")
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
        self.assertNotIn('podman run', selection)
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
