import base64
import hashlib
import json
from pathlib import Path
import tempfile
import unittest

import installer_target as installer


class InstallerRelease(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.file = self.root / "pin.json"
        self.pin = dict(generation=12, source_revision="a" * 40, index="sha256:" + "b" * 64,
                        aarch64="sha256:" + "c" * 64, x86_64="sha256:" + "d" * 64)

    def test_offline_proof_follows_the_envelope_not_its_position(self):
        blobs = self.root / "blobs" / "sha256"
        blobs.mkdir(parents=True)
        layers = []
        for arch in installer.ARCHES:
            folder = self.root / arch
            folder.mkdir()
            envelope = arch.encode()
            bundle = dict(base64Signature=base64.b64encode(envelope).decode(), rekorBundle={"arch": arch})
            (folder / "attestation.bundle.json").write_text(json.dumps(bundle))
            (folder / "attestation.json").write_bytes(envelope + b"\n")
            layers.append({"digest": "sha256:" + hashlib.sha256(envelope).hexdigest()})
        proofs = installer.rekor_proofs(self.root)
        (folder / "attestation.json").write_bytes(b"changed")
        with self.assertRaises(ValueError):
            installer.rekor_proofs(self.root)

        manifest = json.dumps({"layers": [{"digest": self.pin["index"]}, layers[0]]}).encode()
        old = hashlib.sha256(manifest).hexdigest()
        (blobs / old).write_bytes(manifest)
        image = {"digest": self.pin["aarch64"]}
        attachment = {"annotations": {"kind": "dev.cosignproject.cosign/atts"}, "digest": "sha256:" + old}
        index = self.root / "index.json"
        index.write_text(json.dumps({"manifests": [image, attachment]}))
        with self.assertRaises(ValueError):
            installer.include_rekor_proof(self.root, {})
        installer.include_rekor_proof(self.root, proofs)
        saved, updated = installer.read(index)["manifests"]
        self.assertEqual(saved, image)
        blob = blobs / updated["digest"].split(":")[1]
        self.assertEqual(list(blobs.iterdir()), [blob])
        self.assertEqual(updated["size"], blob.stat().st_size)
        self.assertEqual(blob.name, hashlib.sha256(blob.read_bytes()).hexdigest())
        other, selected = installer.read(blob)["layers"]
        self.assertNotIn("annotations", other)
        proof = json.loads(selected["annotations"]["dev.sigstore.cosign/bundle"])
        self.assertEqual(proof, {"arch": "aarch64"})

    def test_vm_only_build_cannot_be_signed(self):
        installer.prepare(None, "aarch64", self.root)
        self.assertEqual(installer.select(None, "aarch64", self.root), "")
        with self.assertRaisesRegex(ValueError, "VM-only"):
            installer.check(None, self.root)
        with self.assertRaisesRegex(ValueError, "different release"):
            installer.select(self.pin, "aarch64", self.root)

    def test_invalid_release(self):
        for patch in [dict(generation=True), dict(index=self.pin["aarch64"]),
                      dict(x86_64="latest"), dict(source_revision="main"), dict(extra=1)]:
            self.file.write_text(json.dumps(self.pin | patch))
            with self.assertRaises(ValueError):
                installer.load_pin(self.file)
        self.file.write_text('{"index":"other",' + json.dumps(self.pin)[1:])
        with self.assertRaisesRegex(ValueError, "duplicate"):
            installer.load_pin(self.file)

    def test_select_and_sign_both_media(self):
        for arch in ("aarch64", "x86_64"):
            folder = self.root / arch
            directory = folder / "target"
            directory.mkdir(parents=True)
            (folder / "selection.json").write_text(json.dumps(self.pin))
            target = dict(repository="registry.tilo.so/tilo/tilo", architecture=arch,
                          target_digest=self.pin[arch], hardware_profile="generic",
                          update_origin="registry.tilo.so/tilo/tilo:gen12")
            metadata = dict(target, schema="tilo.installer-offline-target.v1")
            (directory / "target.json").write_text(json.dumps(metadata))
            self.assertEqual(installer.select(self.pin, arch, folder), str(directory))
            (directory / "target.json").write_text(json.dumps(dict(metadata, hardware_profile="lenovo-83ed")))
            with self.assertRaises(ValueError):
                installer.select(self.pin, arch, folder)
            source = dict(architecture=arch, trust="unsigned-live-signed-target",
                          target=target, os_release=self.pin)
            (folder / "source.json").write_text(json.dumps(source))
        installer.check(self.pin, self.root)
        for patch in [dict(trust="development-unsigned"), dict(architecture="aarch64"),
                      dict(os_release=dict(self.pin, index="sha256:" + "e" * 64)),
                      dict(target=dict(target, target_digest=self.pin["aarch64"])),
                      dict(target=dict(target, update_origin="registry.tilo.so/tilo/tilo:gen11"))]:
            (folder / "source.json").write_text(json.dumps(source | patch))
            with self.assertRaisesRegex(ValueError, "x86_64"):
                installer.check(self.pin, self.root)

    def test_os_release_receipts(self):
        for part, tag in [("index", "gen12"), ("aarch64", "gen12-aarch64"), ("x86_64", "gen12-x86_64")]:
            folder = self.root / part
            folder.mkdir()
            receipt = dict(schemaVersion=3, repository="registry.tilo.so/tilo/tilo",
                           digest=self.pin[part], tags=[tag], signed=True,
                           sourceRevision=self.pin["source_revision"])
            path = folder / "receipt.json"
            path.write_text(json.dumps(receipt))
        self.assertEqual(installer.from_receipts(self.root), self.pin)
        for patch in [dict(existing=True, signed=False), dict(tags=["gen11-x86_64"]),
                      dict(repository="code.tilo.so/tilo/tilo"), dict(sourceRevision="f" * 40)]:
            path.write_text(json.dumps(receipt | patch))
            with self.assertRaises(ValueError):
                installer.from_receipts(self.root)


if __name__ == "__main__":
    unittest.main()
