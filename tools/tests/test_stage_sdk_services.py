#!/usr/bin/env python3
"""Exercise fresh-build identity declarations on the real packaging stamp path."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import subprocess
import tempfile
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[2]
IDENTITY = "optional@{}".format(
    tomllib.loads((ROOT / "os/usr/share/tilo/system-interfaces.toml").read_text())["interfaces"]["runtime"]
)
RUNTIME = "tilo-runtime/2026.07+native." + "a" * 32


class SdkServiceStagingTests(unittest.TestCase):
    def stamped(self, source):
        """The stamp script run over `source` in a manifest of its own: the manifest and how the
        script ended."""
        temp = tempfile.TemporaryDirectory(prefix="tilo-sdk-services-")
        self.addCleanup(temp.cleanup)
        manifest = Path(temp.name) / "manifest.toml"
        manifest.write_text(source)
        result = subprocess.run(
            ["bash", str(ROOT / "os/scripts/stamp-runtime.sh"), str(manifest), RUNTIME],
            capture_output=True, text=True,
        )
        return manifest, result

    def stamp(self, source):
        manifest, result = self.stamped(source)
        self.assertEqual(result.returncode, 0, result.stderr)
        return manifest

    def test_the_identity_requirement_is_the_runtime_version_the_image_serves(self):
        original = (ROOT / "crates/desktop/phone/tilo-app.toml").read_text()
        staged = tomllib.loads(self.stamp(original).read_text())
        self.assertEqual(staged["sandbox"]["services"]["identity"], IDENTITY)

    def test_actual_app_staging_adds_only_negotiated_identity_requirement(self):
        original = (ROOT / "crates/desktop/phone/tilo-app.toml").read_text()
        expected = tomllib.loads(original)
        expected["package"]["runtime"] = RUNTIME
        expected["sandbox"]["services"]["identity"] = IDENTITY
        manifest = self.stamp(original)
        self.assertEqual(tomllib.loads(manifest.read_text()), expected)
        # Already-staged output is idempotent and retains publisher/trust inputs.
        before = manifest.read_bytes()
        subprocess.run(
            ["python3", str(ROOT / "tools/apps/stage_sdk_services.py"), str(manifest)],
            check=True,
        )
        self.assertEqual(manifest.read_bytes(), before)

    def test_every_current_sdk_app_manifest_can_declare_presentation(self):
        # The native apps the tree packs as a tapp: each manifest that links the Tilo runtime,
        # which is stamped. A tilolang package's manifest describes a surface, not a linked
        # native runtime, so it is not stamped here.
        listed = sorted({*ROOT.glob("apps/*/tilo-app.toml"), *ROOT.glob("crates/*/*/tilo-app.toml"),
                         *ROOT.glob("crates/*/*/*.tilo-app.toml")})
        manifests = [path for path in listed
                     if tomllib.loads(path.read_text()).get("package", {})
                     .get("runtime", "").startswith("tilo-runtime/")]
        self.assertTrue(manifests, "the tree packs no native app")
        # Each app's stamp is a few processes that mostly wait; the apps' run side by side.
        with ThreadPoolExecutor(max_workers=8) as pool:
            stamps = list(pool.map(lambda authored: self.stamped(authored.read_text()), manifests))
        for authored, (manifest, result) in zip(manifests, stamps):
            with self.subTest(app=authored.parent.name):
                self.assertEqual(result.returncode, 0, result.stderr)
                original = tomllib.loads(authored.read_text())
                staged = tomllib.loads(manifest.read_text())
                self.assertEqual(
                    staged["sandbox"]["services"]["identity"],
                    original.get("sandbox", {}).get("services", {}).get("identity", IDENTITY),
                )

    def test_authored_legacy_identity_contract_remains_legacy(self):
        original = (ROOT / "crates/desktop/phone/tilo-app.toml").read_text()
        original = original.replace("[sandbox.services]", '[sandbox.services]\nidentity = "required@1"')
        expected = tomllib.loads(original)
        expected["package"]["runtime"] = RUNTIME
        manifest = self.stamp(original)
        self.assertEqual(tomllib.loads(manifest.read_text()), expected)

    def test_missing_service_table_is_created_without_other_defaults(self):
        source = '[package]\nkind="app"\nruntime="tilo-runtime/2026.07"\n[sandbox]\nseccomp="tilo-default"\n'
        manifest = self.stamp(source)
        self.assertEqual(tomllib.loads(manifest.read_text())["sandbox"], {
            "seccomp": "tilo-default", "services": {"identity": IDENTITY},
        })

    def test_unbound_runtime_and_non_app_are_refused_without_mutation(self):
        with tempfile.TemporaryDirectory(prefix="tilo-sdk-refusal-") as directory:
            manifest = Path(directory) / "manifest.toml"
            for source in (
                '[package]\nkind="app"\nruntime="tilo-runtime/2026.07"\n',
                f'[package]\nkind="tool"\nruntime="{RUNTIME}"\n',
            ):
                manifest.write_text(source)
                result = subprocess.run(
                    ["python3", str(ROOT / "tools/apps/stage_sdk_services.py"), str(manifest)],
                    capture_output=True, text=True,
                )
                self.assertNotEqual(result.returncode, 0)
                self.assertEqual(manifest.read_text(), source)


if __name__ == "__main__":
    unittest.main()
