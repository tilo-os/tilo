"""Native verification must compile gateway server tests, not only its clients."""
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib
import unittest
import sys

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools" / "ci"))
SPEC = importlib.util.spec_from_file_location("package_features", ROOT / "tools/ci/package_features.py")
features = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(features)


# t runs its tests with CI set; only then does the wrapper add workspace-unify.
CI_ENV = {**os.environ, "CI": "true"}


class GatewayFeaturesTests(unittest.TestCase):
    def test_recipe_covers_the_production_features_but_not_client_dependents(self):
        manifest = tomllib.loads((ROOT / "crates/integrations/model-gateway/Cargo.toml").read_text())
        declared = manifest["features"]
        self.assertEqual(declared["default"], [])
        self.assertIn("server", declared["local-models"])
        self.assertIn("server", declared["host-backend"])
        self.assertEqual(features.arguments(["tilo-host", "tilo-agent-session"]), [])
        argv = features.arguments(["tilo-model-gateway"])
        self.assertEqual(argv[0], "--features")
        self.assertEqual(set(argv[1].split(",")),
                         {"tilo-model-gateway/local-models", "tilo-model-gateway/host-backend",
                          "tilo-model-gateway/runtime-client"})
        for binary in manifest["bin"]:
            self.assertIn("server", binary["required-features"])

    def added_flags(self, argv, command):
        """What the wrapper added after the command a caller gave it.

        Named flags, not positions: with CI set a run that names its packages
        builds them beside the family's `unify` member, and a test run takes
        CI's profile and the no-fail-fast the timings need. Features are never
        added this way; they come through that member's manifest. A nextest run's
        filter is composed with the leave-outs every run takes, so its value is
        the one the caller gave and those terms.
        """
        self.assertGreaterEqual(len(argv), len(command))
        filter_at = command.index("-E") + 1 if "-E" in command else None
        for at, (got, want) in enumerate(zip(argv, command)):
            if at == filter_at:
                self.assertTrue(got.startswith(f"({want}) & ("), got)
            else:
                self.assertEqual(got, want, f"argument {at}")
        extra = list(argv[len(command):])
        for flag, value in (("-p", "workspace-unify"), ("--profile", "ci")):
            if flag in extra:
                at = extra.index(flag)
                self.assertEqual(extra[at:at + 2], [flag, value], extra)
                del extra[at:at + 2]
        if "--no-fail-fast" in extra:
            extra.remove("--no-fail-fast")
        return extra

    def test_ci_and_t_wrapper_execute_the_gateway_recipe_without_workspace_features(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            ci = root / "tools/ci"
            ci.mkdir(parents=True)
            for name in ("nextest.sh", "handed.sh", "package_features.py", "nextest_filters.py"):
                shutil.copy(ROOT / "tools/ci" / name, ci / name)
            (root / ".config").mkdir()
            for name in ("nextest-filters.toml", "nextest.toml"):
                shutil.copy(ROOT / ".config" / name, root / ".config" / name)
            # A nextest run executes as given (its profile sets up the test
            # environment); other commands run under tools/test-env.sh.
            (root / "tools/test-env.sh").write_text(
                "#!/bin/sh\npython3 -c 'import json,sys; print(json.dumps(sys.argv[1:]))' \"$@\"\n")
            bin_dir = root / "bin"
            bin_dir.mkdir()
            (bin_dir / "cargo").write_text(
                "#!/bin/sh\npython3 -c 'import json,sys; print(json.dumps([\"cargo\", *sys.argv[1:]]))' \"$@\"\n")
            (bin_dir / "cargo").chmod(0o755)
            env = {**CI_ENV, "PATH": f"{bin_dir}:{CI_ENV['PATH']}"}
            for package in ("tilo-model-gateway", "calendar"):
                with self.subTest(package=package):
                    command = ["cargo", "nextest", "run", "--locked", "-p", package,
                               "-E", "all()"]
                    result = subprocess.run(
                        ["bash", str(ci / "nextest.sh"), *command],
                        capture_output=True, text=True, check=True, env=env)
                    argv = json.loads(result.stdout)
                    self.assertEqual(self.added_flags(argv, command), [])
                    # Its tests' features come through workspace-unify, never as --features.
                    self.assertIn("workspace-unify", argv[len(command):])
                    self.assertNotIn("--features", argv)
                    self.assertNotIn("--all-features", argv)
                    self.assertNotIn("--workspace", argv)
            command = ["cargo", "nextest", "run", "--locked", "-p", "calendar",
                       "--package", "tilo-model-gateway", "-E", "all()"]
            result = subprocess.run(
                ["bash", str(ci / "nextest.sh"), *command],
                capture_output=True, text=True, check=True, env=env)
            self.assertEqual(self.added_flags(json.loads(result.stdout), command), [])
            anchor = tomllib.loads((ROOT / "tools/workspace-unify/Cargo.toml").read_text())
            for table in anchor["target"].values():
                gateway = table.get("dependencies", {}).get("tilo-model-gateway")
                if gateway is not None:
                    self.assertLessEqual(set(features.NATIVE_TEST_FEATURES["tilo-model-gateway"]),
                                         set(gateway["features"]))
            command = ["cargo", "check", "--locked", "-p", "tilo-model-gateway"]
            result = subprocess.run(
                ["bash", str(ci / "nextest.sh"), *command],
                capture_output=True, text=True, check=True, env=env)
            self.assertEqual(json.loads(result.stdout), command)



if __name__ == "__main__":
    unittest.main()
