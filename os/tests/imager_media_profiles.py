#!/usr/bin/env python3
"""Profile provenance and real packaging/catalog entrypoints with tiny fixtures."""

import hashlib
import importlib.util
import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
from restart_fixture import restart_fixture

REPO = Path(__file__).resolve().parents[2]
PACKAGING = REPO / "apps/imager/packaging"
spec = importlib.util.spec_from_file_location("media_provenance", PACKAGING / "media-provenance.py")
provenance = importlib.util.module_from_spec(spec)
spec.loader.exec_module(provenance)
IMAGE_ID = "sha256:" + "a" * 64


class MediaProfilesTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory(prefix="tilo media profile ")
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)
        self.qcow = self.root / "installer.qcow2"
        self.qcow.write_bytes(b"tiny installer bytes; never a block device")
        self.definition = provenance.hardware.load_definition("lenovo-83ed")
        self.profile = {
            "schema_version": 1, "id": "lenovo-83ed", "architecture": "aarch64",
            "devicetree": "/usr/lib/modules/fixture/dtb/" + self.definition["devicetree"],
            "devicetree_sha256": "b" * 64,
            "target_update_ref": "code.tilo.so/tilo/tilo:board-fixture",
        }

    def create_sidecar(self, qcow=None, image_id=IMAGE_ID):
        snapshot = {"profile_json": json.dumps(self.profile) + "\n", "definition": self.definition}
        with mock.patch.object(provenance.subprocess, "check_output", side_effect=[
            image_id + " arm64\n", json.dumps(snapshot)
        ]) as podman:
            path = provenance.create("localhost/tilo-installer:fixture", qcow or self.qcow)
        return path, podman.call_args_list

    def test_final_image_metadata_binding(self):
        with self.subTest(phase="final_image_is_read_by_immutable_id_and_profile_payload_is_bound"):
            path, calls = self.create_sidecar()
            command = calls[1].args[0]
            self.assertIn(IMAGE_ID.removeprefix("sha256:"), command)
            self.assertNotIn("localhost/tilo-installer:fixture", command)
            self.assertIn("--read-only", command)
            self.assertIn("--network=none", command)
            record = json.loads(path.read_text())
            self.assertEqual(record["profile_sha256"], hashlib.sha256(record["profile_json"].encode()).hexdigest())
            checked = provenance.validate(self.qcow, "aarch64", "lenovo-83ed")
            self.assertEqual(checked["source_image_id"], IMAGE_ID)
            self.assertEqual(checked["target_update_ref"], self.profile["target_update_ref"])
        restart_fixture(self)
        with self.subTest(phase="native_podman_bare_sha256_image_id_is_normalized"):
            path, calls = self.create_sidecar(image_id=IMAGE_ID.removeprefix("sha256:"))
            self.assertEqual(json.loads(path.read_text())["source_image_id"], IMAGE_ID)
            self.assertIn(IMAGE_ID.removeprefix("sha256:"), calls[1].args[0])
        restart_fixture(self)
        with self.subTest(phase="dangling_generic_sidecar_cannot_downgrade_to_legacy_missing_metadata"):
            Path(str(self.qcow) + ".hardware.json").symlink_to(self.root / "missing.json")
            with self.assertRaisesRegex(ValueError, "symlink"):
                provenance.validate(self.qcow, "aarch64", "generic")

    def test_pi_media_follows_the_sealed_image_and_rejects_a_board_change(self):
        for board in ("raspberry-pi-4b", "raspberry-pi-400", "raspberry-pi-cm4-io",
                      "raspberry-pi-5", "raspberry-pi-5-d0", "raspberry-pi-500"):
            definition = provenance.hardware.load_definition(board)
            payload = dict(self.profile, id=board,
                           devicetree="/usr/lib/modules/fixture/dtb/" + definition["devicetree"])
            snapshot = {"profile_json": json.dumps(payload), "definition": definition}
            responses = [IMAGE_ID + " arm64", json.dumps(snapshot),
                         "b" * 64 + " arm64", json.dumps({"profile_json": None, "definition": None})]
            with mock.patch.object(provenance.subprocess, "check_output", side_effect=responses):
                selected = provenance.image_metadata("installer")["hardware_profile"]
                self.assertEqual(selected, board)
                with self.assertRaisesRegex(ValueError, "changed during disk assembly"):
                    provenance.create("installer", self.qcow, selected)
            self.assertFalse(Path(str(self.qcow) + ".hardware.json").exists())

    def generic_sidecar(self, arch, qcow=None):
        qcow = qcow or self.qcow
        record = {"schema_version": 1, "source_image_id": IMAGE_ID,
                  "architecture": arch, "hardware_profile": "generic",
                  "profile_json": None, "profile_sha256": None, "definition": None,
                  "qcow2_sha256": hashlib.sha256(qcow.read_bytes()).hexdigest(),
                  "qcow2_size": qcow.stat().st_size}
        path = Path(str(qcow) + ".hardware.json")
        path.write_text(json.dumps(record))
        return path

    def test_board_profile_provenance(self):
        with self.subTest(phase="board_media_needs_provenance_and_matching_declared_architecture"):
            with self.assertRaisesRegex(ValueError, "provenance sidecar"):
                provenance.validate(self.qcow, "aarch64", "generic")
            for arch, name in (("aarch64", "lenovo-83ed"), ("x86_64", "lenovo-83ed"),
                               ("aarch64", "../board"), ("aarch64", "undefined-board")):
                with self.subTest(arch=arch, name=name), self.assertRaises(ValueError):
                    provenance.validate(self.qcow, arch, name)
        restart_fixture(self)
        with self.subTest(phase="changed_qcow_profile_hash_or_requested_profile_is_rejected"):
            path, _ = self.create_sidecar()
            original = self.qcow.read_bytes()
            self.qcow.write_bytes(original + b"changed")
            with self.assertRaisesRegex(ValueError, "qcow2 changed"):
                provenance.validate(self.qcow, "aarch64", "lenovo-83ed")
            self.qcow.write_bytes(original)
            with self.assertRaisesRegex(ValueError, "packaging profile"):
                provenance.validate(self.qcow, "aarch64", "generic")
            record = json.loads(path.read_text())
            record["profile_sha256"] = "0" * 64
            path.write_text(json.dumps(record))
            with self.assertRaisesRegex(ValueError, "invalid profile"):
                provenance.validate(self.qcow, "aarch64", "lenovo-83ed")
        restart_fixture(self)
        with self.subTest(phase="untrusted_update_origin_or_changed_definition_cannot_be_recorded"):
            self.profile["target_update_ref"] = "untrusted.example/tilo:latest"
            with self.assertRaises(ValueError):
                self.create_sidecar()
            self.profile["target_update_ref"] = "code.tilo.so/tilo/tilo:board-fixture"
            self.definition["firmware"] = {}
            with self.assertRaisesRegex(ValueError, "reviewed packaging definition"):
                self.create_sidecar()
        restart_fixture(self)
        with self.subTest(phase="real_packagers_publish_generic_and_board_media_in_the_current_catalog"):
            self.packaging_fixture()
            for arch in ("x86_64", "aarch64"):
                sidecar = self.generic_sidecar(arch)
                result = self.package(arch)
                sidecar.unlink()
                self.assertEqual(result.returncode, 0, result.stderr)
                archive = self.assets / f"tilo-installer-linux-{arch}.img.zst"
                digest = hashlib.sha256(archive.read_bytes()).hexdigest()
                self.assertEqual(archive.with_suffix(".zst.sha256").read_text(), f"{digest}  {archive.name}\n")
                fragment = json.loads((self.assets / f"catalog-{arch}.json").read_text())
                self.assertEqual(fragment["archive_sha256"], digest)
            generic_out = self.root / "catalog-generic"
            result = self.catalog(generic_out)
            self.assertEqual(result.returncode, 0, result.stderr)
            generic = json.loads((generic_out / "tilo-installer-catalog-v2.json").read_text())
            self.assertEqual(generic["schema"], 2)
            self.assertEqual({release["hardware_profile"] for release in generic["releases"]}, {"generic"})
            board_qcow = self.root / "board.qcow2"
            board_qcow.write_bytes(b"different board installer bytes")
            self.create_sidecar(board_qcow)
            result = self.package("aarch64", "lenovo-83ed", board_qcow)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertTrue((self.assets / "tilo-installer-linux-aarch64.img.zst").is_file())
            self.assertTrue((self.assets / "tilo-installer-linux-aarch64-lenovo-83ed.img.zst").is_file())
            board_out = self.root / "catalog-board"
            result = self.catalog(board_out)
            self.assertEqual(result.returncode, 0, result.stderr)
            catalog = json.loads((board_out / "tilo-installer-catalog-v2.json").read_text())
            self.assertEqual(catalog["schema"], 2)
            self.assertEqual(len(catalog["releases"]), 3)
            board = next(release for release in catalog["releases"] if release["hardware_profile"] == "lenovo-83ed")
            generic = next(release for release in catalog["releases"] if release["hardware_profile"] == "generic" and release["arch"] == "aarch64")
            self.assertNotEqual(board["image_sha256"], generic["image_sha256"])
            self.assertEqual(board["provenance"]["source_image_id"], IMAGE_ID)
            self.assertTrue(board["url"].endswith("aarch64-lenovo-83ed.img.zst"))
            shutil.copyfile(self.assets / "catalog-aarch64-lenovo-83ed.json", self.assets / "catalog-duplicate.json")
            result = self.catalog(self.root / "catalog-duplicate")
            self.assertNotEqual(result.returncode, 0, "duplicate hardware identity was accepted")
        restart_fixture(self)
        with self.subTest(phase="real_packager_rejects_board_without_provenance_before_creating_media"):
            self.packaging_fixture()
            result = self.package("aarch64", "lenovo-83ed")
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("provenance sidecar", result.stderr)
            self.assertFalse(self.assets.exists())

    def test_release_rechecks_original_bytes_after_bundle_export(self):
        self.packaging_fixture()
        arch = os.uname().machine
        disk = self.root / "disk.qcow2"
        # A standalone v3 header. The tiny converter below emits one raw sector
        # per virtual sector, without carrying the QCOW2 header into the export.
        header = bytearray(112)
        struct.pack_into(">IIQIIQ", header, 0, 0x514649fb, 3, 0, 0, 16, 65536)
        struct.pack_into(">II", header, 96, 4, 112)
        disk.write_bytes(header)
        converter = self.root / "bin/qemu-img"
        converter.write_text('#!/bin/bash\nset -eu\ntruncate -s "$RAW_SIZE" "${@: -1}"\n')
        sidecar = self.generic_sidecar(arch, disk)
        digest = provenance.digest(disk)
        (self.root / "disk.qcow2.sha256").write_text(f"{digest}  disk.qcow2\n")
        (self.root / "source.json").write_text(json.dumps({
            "architecture": arch, "source_image_digest": IMAGE_ID, "medium_file": disk.name,
            "medium_sha256": digest, "media_provenance_sha256": provenance.digest(sidecar),
        }))
        repo = self.root / "repo"
        exporter = repo / "os/dev/export-internal-bundle.sh"
        exporter.write_text("""
set -eu
test "$1" = "${1%.img}.img"
mkdir -p "$4/bundle"
echo '{}' > "$4/internal-catalog-$2.json"
if [[ $CHANGE == fail-export ]]; then exit 1; fi
# The archive and the bundle are produced concurrently. Tamper only after
# the compressor has recorded the digest of the unmodified bytes.
until [[ -s "$1.zst.sha256" ]]; do
  (( SECONDS < 10 )) || exit 1
  sleep 0.01
done
cmp "$1" "$1.zst"
if [[ -n $CHANGE ]]; then echo changed >> "$(dirname "$1")/$CHANGE"; fi
""")
        modprobe = self.root / "bin/modprobe"
        modprobe.write_text("#!/bin/sh\nexit 0\n")
        modprobe.chmod(0o755)
        mismatch = "do not match their own checksums"
        for change, size, error in (
            ("", 65536, None),
            ("", 32768, "converted disk has the wrong size"),
            ("fail-export", 65536, "internal bundle did not export"),
            (disk.name, 65536, mismatch),
            (f"tilo-installer-linux-{arch}.img.zst", 65536, mismatch),
        ):
            with self.subTest(change=change, size=size):
                result = subprocess.run(
                    ["bash", str(repo / "tools/ci/publish/installer-release-medium.sh"),
                     "--package", arch, str(self.root), str(self.assets)],
                    env=self.env | {"CHANGE": change, "RAW_SIZE": str(size)},
                    text=True, capture_output=True, timeout=15)
                self.assertFalse(list(self.assets.glob("*.img")))
                if error:
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn(error, result.stderr)
                    if change == "fail-export":
                        self.assertFalse((self.assets / "bundle").exists())
                        self.assertFalse((self.assets / "artifacts.sha256").exists())
                else:
                    self.assertEqual(result.returncode, 0, result.stderr)

    def test_corrupt_archive_never_gets_a_catalog_entry(self):
        self.packaging_fixture()
        self.generic_sidecar("aarch64")
        self.env["CORRUPT_EXPANSION"] = "1"
        result = self.package("aarch64")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("expanded bytes do not match", result.stderr)
        self.assertFalse(list(self.assets.glob("catalog-*.json")))

    def packaging_fixture(self):
        checkout = self.root / "repo"
        for relative in (
            "tools/ci/publish/installer-release-medium.sh",
            "tools/ci/publish/installer-release-package.sh",
            "tools/ci/publish/lib.sh", "tools/ci/publish/build-lib.sh",
            "apps/imager/packaging/package-install-medium.sh",
            "apps/imager/packaging/compress-raw.sh",
            "apps/imager/packaging/build-release-catalog.sh",
            "apps/imager/packaging/media-provenance.py",
            "os/dev/internal-bundle.py", "os/dev/hardware_profile.py",
            "os/hardware/profiles/lenovo-83ed.json",
        ):
            target = checkout / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text((REPO / relative).read_text(), newline="\n")
        bin_dir = self.root / "bin"
        bin_dir.mkdir()
        # Stub conversion/compression only. Actual scripts, provenance checks,
        # jq, SHA-256, sizes, filenames and catalog assembly run unchanged.
        for name, source_arg in (("qemu-img", "-2"), ("zstd", "-3")):
            stub = bin_dir / name
            if name == "zstd":
                body = (
                    '#!/bin/bash\nset -eu\n'
                    'if [ "${1:-}" = "--decompress" ]; then\n'
                    '  cat -- "${@: -1}"\n'
                    '  printf %s "${CORRUPT_EXPANSION:-}"\n'
                    'else\n'
                    '  cp -- "${@: -3:1}" "${@: -1}"\n'
                    'fi\n'
                )
            else:
                body = f'#!/bin/bash\nset -eu\ncp -- "${{@: {source_arg}:1}}" "${{@: -1}}"\n'
            stub.write_text(body)
            stub.chmod(0o755)
        self.env = {"PATH": f"{bin_dir}{os.pathsep}{os.defpath}", "HOME": str(self.root),
                    "GITHUB_REF_NAME": "imager-v1.2.3", "LANG": "C.UTF-8"}
        self.packaging = checkout / "apps/imager/packaging"
        self.assets = self.root / "assets"

    def package(self, arch, profile="generic", qcow=None):
        return subprocess.run(
            ["/bin/bash", str(self.packaging / "package-install-medium.sh"),
             str(qcow or self.qcow), arch, str(self.assets)],
            env=self.env | {"TILO_HARDWARE_PROFILE": profile}, text=True,
            capture_output=True, timeout=15, check=False,
        )

    def catalog(self, output):
        return subprocess.run(
            ["/bin/bash", str(self.packaging / "build-release-catalog.sh"), str(self.assets), str(output)],
            env=self.env, text=True, capture_output=True, timeout=15, check=False,
        )


if __name__ == "__main__":
    unittest.main()
