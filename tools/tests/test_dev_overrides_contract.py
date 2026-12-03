import tempfile
import unittest
from pathlib import Path

from tools.policy.check_dev_overrides_contract import (
    audit,
    manifest_violations,
    release_recipe_violations,
    unread_flags,
)


class DevOverridesContractTests(unittest.TestCase):
    def test_production_builds_are_free_of_dev_override_features(self):
        with self.subTest(phase='reports features in production builds with location and fix'):
            with tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                os_dir = root / "os"
                os_dir.mkdir()
                (os_dir / "Containerfile").write_text(
                    "FROM base\n"
                    "# dev-overrides must never be enabled here\n"
                    "RUN cargo build --release -p shell --features dev-overrides \\\n"
                    "    # --features dev-session in a continuation comment is fine\n"
                    "    && cargo build --release -p shell --features shell/dev-session\n"
                    "RUN cargo build --release --all-features\n"
                    "RUN cargo build --release -p shell --features my-dev-overrides-x\n"
                    "RUN cargo build --release -p shell --features shell/hosted-test-control\n",
                    encoding="utf-8",
                )
                (os_dir / "Containerfile.dev").write_text(
                    "RUN cargo build --release -p shell --features dev-overrides\n",
                    encoding="utf-8",
                )

                violations = audit(os_dir, root)

            self.assertEqual(
                [(v.path, v.line, v.token) for v in violations],
                [
                    ("os/Containerfile", 3, "dev-overrides"),
                    ("os/Containerfile", 5, "dev-session"),
                    ("os/Containerfile", 6, "--all-features"),
                    ("os/Containerfile", 8, "hosted-test-control"),
                ],
            )
            message = str(violations[0])
            self.assertIn("os/Containerfile:3:", message)
            self.assertIn("Why:", message)
            self.assertIn("Fix:", message)


class ReleaseRecipeTests(unittest.TestCase):
    def check(self, files, violations=release_recipe_violations):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name, text in files.items():
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(text, encoding="utf-8")
            return violations(root)

    def test_a_release_recipe_outside_os_may_not_enable_dev_overrides(self):
        found = self.check({
            "dist/macos/build.sh": "cargo build --features dev-overrides\n"
                                   "# dev-overrides in a comment is fine\n",
            "dist/apps/package.sh": "cargo build --features apps/dev-overrides-x\n",
            "dist/rpm/tilo.spec": "cargo build --features dev-overrides\n",
            "dist/build-binaries.sh": "cargo build --features dev-overrides\n",
            "tools/ci/windows/build.sh": "cargo build -p x --features package-store/dev-overrides\n",
            "tools/ci/publish/new.sh": "cargo build --features dev-overrides\n",
            "tools/ci/publish/tilo-sh-check-programs.sh": "cargo build --features dev-overrides\n",
            "dist/dev/session.sh": "cargo build --features dev-overrides\n",
        })
        self.assertEqual([(v.path, v.line) for v in found], [
            ("dist/build-binaries.sh", 1), ("dist/macos/build.sh", 1),
            ("dist/rpm/tilo.spec", 1), ("tools/ci/publish/new.sh", 1),
            ("tools/ci/windows/build.sh", 1)])

    def test_a_shipped_crate_may_not_enable_the_daemons_dev_overrides(self):
        found = self.check({
            "crates/desktop/session/Cargo.toml":
                '[package]\nname = "session"\n\n[dependencies]\n'
                'tilo-runtime = { path = "../runtime", features = ["dev-overrides"] }\n'
                '\n[features]\ndev = ["tilo-runtime/dev-overrides"]\n',
            "crates/os/daemon/Cargo.toml":
                '[package]\nname = "tilo-daemon"\n\n[dev-dependencies]\n'
                'tilo-runtime = { path = "../runtime", features = ["dev-overrides"] }\n',
            "tools/workspace-unify/Cargo.toml":
                '[package]\nname = "workspace-unify"\n\n[dependencies]\n'
                '"tilo-runtime" = { path = "../runtime", features = ["dev-overrides"] }\n',
        }, manifest_violations)
        self.assertEqual([(v.path, v.line) for v in found],
                         [("crates/desktop/session/Cargo.toml", 8),
                          ("crates/desktop/session/Cargo.toml", 5)])

    def test_a_shipped_crate_may_not_enable_the_sessions_dev_overrides(self):
        found = self.check({
            "crates/desktop/shell/Cargo.toml":
                '[package]\nname = "shell"\n\n[dependencies]\n'
                'tilo-session = { path = "../session", features = ["dev-overrides"] }\n',
            "crates/desktop/other/Cargo.toml":
                '[package]\nname = "other"\n\n[dev-dependencies]\n'
                'tilo-session = { path = "../session", features = ["dev-overrides"] }\n',
        }, manifest_violations)
        self.assertEqual([(v.path, v.line) for v in found],
                         [("crates/desktop/shell/Cargo.toml", 5)])

    def test_a_shipped_crate_may_not_enable_the_throwaway_test_identity(self):
        found = self.check({
            "crates/desktop/shell/Cargo.toml":
                '[package]\nname = "shell"\n\n[dependencies]\n'
                'tilo-identity = { path = "../identity", features = ["throwaway-test-identity"] }\n'
                '\n[features]\nthrowaway = ["tilo-identity/throwaway-test-identity"]\n',
            "crates/desktop/other/Cargo.toml":
                '[package]\nname = "other"\n\n[dev-dependencies]\n'
                'tilo-identity = { path = "../identity", features = ["throwaway-test-identity"] }\n',
            "tools/workspace-unify/Cargo.toml":
                '[package]\nname = "workspace-unify"\n\n[dependencies]\n'
                '"tilo-identity" = { path = "../identity", features = ["throwaway-test-identity"] }\n',
        }, manifest_violations)
        self.assertEqual([(v.path, v.line) for v in found],
                         [("crates/desktop/shell/Cargo.toml", 5)])

    def test_a_default_feature_may_not_enable_the_throwaway_test_identity(self):
        found = self.check({
            "crates/desktop/shared/Cargo.toml":
                '[package]\nname = "shared"\n\n[dependencies]\n'
                'tilo-identity = { path = "../identity" }\n'
                '\n[features]\ndefault = ["tilo-identity?/throwaway-test-identity"]\n',
        }, manifest_violations)
        self.assertEqual([(v.path, v.line) for v in found],
                         [("crates/desktop/shared/Cargo.toml", 8)])

    def test_a_workspace_dependency_may_not_enable_the_throwaway_test_identity(self):
        found = self.check({
            "Cargo.toml":
                '[workspace]\nmembers = []\n\n[workspace.dependencies]\n'
                'tilo-identity = { path = "crates/core/tilo-identity",'
                ' features = ["throwaway-test-identity"] }\n',
        }, manifest_violations)
        self.assertEqual([(v.path, v.line) for v in found], [("Cargo.toml", 5)])

    def test_a_release_recipe_may_not_enable_the_throwaway_test_identity(self):
        container = self.check({
            "os/Containerfile":
                "RUN cargo build --release --features tilo-identity/throwaway-test-identity\n",
        }, lambda root: audit(root / "os", root))
        self.assertEqual([(v.path, v.line, v.token) for v in container],
                         [("os/Containerfile", 1, "throwaway-test-identity")])
        recipe = self.check({
            "dist/build-binaries.sh":
                "cargo build --release --features tilo-identity/throwaway-test-identity\n",
        })
        self.assertEqual([(v.path, v.line) for v in recipe],
                         [("dist/build-binaries.sh", 1)])

    def test_a_release_recipe_may_not_force_debug_assertions(self):
        containers = self.check({
            "os/Containerfile": "RUN CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS=1 "
                               "CARGO_PROFILE_INITRD_DEBUG_ASSERTIONS=1 cargo build\n",
        }, lambda root: audit(root / "os", root))
        self.assertEqual([(v.path, v.token) for v in containers],
                         [("os/Containerfile", "CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS"),
                          ("os/Containerfile", "CARGO_PROFILE_INITRD_DEBUG_ASSERTIONS")])
        self.assertEqual([(v.path, v.token) for v in self.check({
            "dist/build-binaries.sh": 'RUSTFLAGS="-Cdebug-assertions" cargo build\n',
            "dist/arch/PKGBUILD": "cargo build --config profile.release.debug-assertions=true\n",
        })], [("dist/arch/PKGBUILD", "debug-assertions"), ("dist/build-binaries.sh", "debug-assertions")])

    def test_a_nix_or_arch_recipe_may_not_enable_dev_overrides(self):
        found = self.check({
            "dist/nix/package.nix": 'features = [ "dev-overrides" ];\n',
            "dist/arch/PKGBUILD": "build() {\n  cargo build --release --features dev-overrides\n}\n",
        })
        self.assertEqual([(v.path, v.line) for v in found],
                         [("dist/arch/PKGBUILD", 2), ("dist/nix/package.nix", 1)])

    def test_only_the_lounge_checks_arm_may_enable_dev_overrides(self):
        found = self.check({
            "tools/ci/publish/lounge-app-programs.sh":
                "case $launcher in\n"
                "  check) launcher_features=(--features dev-overrides) ;;\n"
                "  release) launcher_features=(--features dev-overrides) ;;\n"
                "esac\n",
        })
        self.assertEqual([(v.path, v.line) for v in found],
                         [("tools/ci/publish/lounge-app-programs.sh", 3)])


def documented(files: dict[str, str]) -> list[str]:
    """The flags the page in `files` documents that nothing in the tree reads."""
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        doc = root / "docs" / "performance-flags.md"
        doc.parent.mkdir(parents=True)
        doc.write_text(files.pop("docs/performance-flags.md"), encoding="utf-8")
        for name, text in files.items():
            path = root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8")
        return [flag.flag for flag in unread_flags(root, doc)]


PAGE = """| Variable | Default | Effect |
| -------- | ------- | ------ |
| `TILO_READ` | off | read by the runtime |
| `TILO_EXPORTED` | off | a launcher hands it on |
| `TILO_SHELL` | off | a script reads it |
| `TILO_PYTHON` | off | a harness reads it |
| `TILO_PASSED_ONLY` | off | a harness hands it on |
"""


class DocumentedFlagTests(unittest.TestCase):
    def test_a_flag_the_runtime_reads_passes(self):
        self.assertEqual(documented({
            "docs/performance-flags.md": "`TILO_READ`\n",
            "crates/ui/src/env.rs": 'let grade = std::env::var("TILO_READ");\n',
        }), [])

    def test_a_flag_only_a_launcher_exports_is_reported(self):
        self.assertEqual(documented({
            "docs/performance-flags.md": "| `TILO_EXPORTED` | off | nothing reads it |\n",
            "dist/session/run": "#!/bin/sh\nexport TILO_EXPORTED=1\n",
        }), ["TILO_EXPORTED"])

    def test_a_flag_a_script_expands_passes(self):
        self.assertEqual(documented({
            "docs/performance-flags.md": "| `TILO_SHELL` | 800x600 | a script reads it |\n",
            "dist/dev/session.sh": 'size=${TILO_SHELL:-800x600}\n',
        }), [])

    def test_a_flag_a_harness_reads_passes_and_one_it_only_passes_on_does_not(self):
        files = {
            "docs/performance-flags.md": PAGE,
            "crates/ui/src/env.rs": 'let read = std::env::var("TILO_READ");\n'
                                    'let size = std::env::var("TILO_HEADLESS_SIZE");\n',
            "dist/dev/session.sh": 'size=${TILO_SHELL:-800x600}\n',
            "scripts/bench.py": 'import os\n'
                                'hz = os.environ.get("TILO_PYTHON", "60")\n'
                                'env = {"TILO_PASSED_ONLY": str(hz)}\n',
        }
        self.assertEqual(documented(files), ["TILO_EXPORTED", "TILO_PASSED_ONLY"])

    def test_the_page_naming_a_flag_is_never_its_reader(self):
        self.assertEqual(documented({
            "docs/performance-flags.md": "`TILO_READ` and again `TILO_READ`\n",
        }), ["TILO_READ"])


if __name__ == "__main__":
    unittest.main()
