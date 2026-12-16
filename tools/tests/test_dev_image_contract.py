import importlib.util
import json
import shutil
import sys
import tempfile
import unittest
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]


def load(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


check = load("check_dev_image_contract_under_test", REPO / "tools/policy/check_dev_image_contract.py")


class DevImageContractTests(unittest.TestCase):
    def fixture(self) -> Path:
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        root = Path(temporary.name)
        for name in ("os/Containerfile", "os/Containerfile.dev", "os/Containerfile.host-dev", "t.toml",
                     "os/image/compile.sh", "os/dev/resolve-rpm-snapshot.sh", "os/components.toml",
                     "os/scripts/install-components.py", "os/etc/containers/policy.json",
                     "os/scripts/builder-packages.py", "os/scripts/builder-packages.txt",
                     "os/dev/derive-rpm-package-set.py"):
            (root / name).parent.mkdir(parents=True, exist_ok=True)
            shutil.copy(REPO / name, root / name)
        (root / ".forgejo/workflows").mkdir(parents=True)
        (root / "tools").mkdir()
        return root

    def edit(self, path: Path, old: str, new: str) -> None:
        text = path.read_text(encoding="utf-8")
        self.assertIn(old, text)
        path.write_text(text.replace(old, new, 1), encoding="utf-8")

    def findings(self, root: Path) -> list[str]:
        return [str(f) for f in check.audit(root)]

    def line_of(self, path: Path, needle: str) -> int:
        return next(n for n, t in enumerate(path.read_text().splitlines(), 1) if needle in t)

    def test_fixture_passes_with_one_snapshot_pin_and_labelled_dev_image(self):
        with self.subTest(phase='fixture passes'):
            self.assertEqual(self.findings(self.fixture()), [])
        with self.subTest(phase='snapshot pin has one home'):
            root = self.fixture()
            self.edit(root / "os/Containerfile.dev", "ARG RPMS_REF\n",
                      "ARG RPMS_REF=registry.tilo.so/tilo/rpms@sha256:0\n")
            self.assertIn("RPMS_REF has a default", "\n".join(self.findings(root)))
        with self.subTest(phase='rust toolchain is digest pinned'):
            root = self.fixture()
            dev = root / "os/Containerfile.dev"
            text = dev.read_text(encoding="utf-8")
            pinned = next(line for line in text.splitlines() if line.startswith("ARG RUST_TOOLCHAIN_IMAGE="))
            self.edit(dev, pinned, "ARG RUST_TOOLCHAIN_IMAGE=registry.tilo.so/tilo/tilo-builder:latest")
            self.assertIn("RUST_TOOLCHAIN_IMAGE is not a digest-pinned tilo-builder image",
                          "\n".join(self.findings(root)))
        with self.subTest(phase='builder packages leave out fedora rust'):
            listed = (REPO / "os/scripts/builder-packages.txt").read_text(encoding="utf-8").split()
            self.assertNotIn("rust", listed)
            self.assertNotIn("cargo", listed)
            self.assertNotIn("rust-std-static-wasm32-unknown-unknown", listed)
            self.assertIn("sccache", listed)
        with self.subTest(phase='builder package drift fails'):
            root = self.fixture()
            self.edit(root / "os/Containerfile", "        nasm \\\n", "        nasm mold \\\n")
            errors = "\n".join(self.findings(root))
            self.assertIn("os/scripts/builder-packages.txt: differs from the packages", errors)
            self.assertIn("missing: mold", errors)
            self.assertIn("builder-packages.py --write", errors)
        with self.subTest(phase='dev image must label and unseal'):
            root = self.fixture()
            dev = root / "os/Containerfile.dev"
            self.edit(dev, 'LABEL sh.tilo.image.flavour="dev"', "LABEL sh.tilo.image.other=x")
            self.edit(dev, "python3 /run/tilo-dev/os/scripts/unseal-rootfs.py /", "true")
            errors = "\n".join(self.findings(root))
            self.assertIn('does not label the image sh.tilo.image.flavour="dev"', errors)
            self.assertIn("never runs os/scripts/unseal-rootfs.py", errors)

    def test_a_build_leaves_out_the_rule_that_reads_every_script(self):
        root = self.fixture()
        bad = root / "os/dev/tags-the-dev-image-as-production.sh"
        bad.parent.mkdir(parents=True, exist_ok=True)
        bad.write_text("podman build -f os/Containerfile.dev -t localhost/tilo:latest .\n"
                       "podman push localhost/tilo:latest registry.tilo.so/tilo/tilo:latest\n",
                       encoding="utf-8")
        self.assertIn("registry.tilo.so/tilo/tilo", "\n".join(self.findings(root)))
        # An image build checks its own files and leaves this one scan to the policy suite: the
        # build is keyed by what it reads, and this rule reads every script in the repository.
        self.assertEqual(check.audit_image(root), [])

    def test_image_checks_need_no_ci_graph_but_policy_requires_it(self):
        root = self.fixture()
        (root / "t.toml").unlink()
        self.assertEqual(check.audit_image(root), [])
        self.assertIn("t.toml: cannot be read", "\n".join(self.findings(root)))

    def test_dev_server_image_stays_a_development_image(self):
        with self.subTest(phase='it adds to the server image instead of copying it'):
            root = self.fixture()
            self.edit(root / "os/Containerfile.host-dev", "FROM final AS dev-server",
                      "FROM localhost/tilo-host-base:built AS dev-server")
            errors = "\n".join(self.findings(root))
            self.assertIn("does not build on the server image's own last stage", errors)
        with self.subTest(phase='the development label, the server flavour and base.json alone'):
            root = self.fixture()
            recipe = root / "os/Containerfile.host-dev"
            self.edit(recipe, 'sh.tilo.image.development="true"', 'sh.tilo.image.flavour="dev"')
            self.edit(recipe, "finalize-dev-image.py --base-only \\", "finalize-dev-image.py \\")
            errors = "\n".join(self.findings(root))
            self.assertIn('does not label the image sh.tilo.image.development="true"', errors)
            self.assertIn("relabels the server's flavour", errors)
            self.assertIn("never writes base.json with os/scripts/finalize-dev-image.py --base-only", errors)
        with self.subTest(phase='its seal is the seal step\'s'):
            root = self.fixture()
            self.edit(root / "os/Containerfile.host-dev", "COPY vm-units/ /usr/lib/systemd/system/\n",
                      "COPY vm-units/ /usr/lib/systemd/system/\nRUN bootc container ukify --rootfs /\n")
            self.assertIn("builds, installs or removes a UKI", "\n".join(self.findings(root)))
        with self.subTest(phase='nothing that signs, publishes or a tag runs depends on it'):
            root = self.fixture()
            (root / "t.toml").write_text(
                (root / "t.toml").read_text(encoding="utf-8")
                + '\n[[check]]\nname = "sign-host-dev"\nrun = "bash tools/ci/publish/oci-sign.sh x y"\n'
                'needs = ["server-installer-medium-dev-x86_64"]\nid_token = ["sts.amazonaws.com"]\n'
                'on = ["tag:v*"]\n', encoding="utf-8")
            errors = "\n".join(self.findings(root))
            self.assertIn("t.toml: check sign-host-dev: depends on image-host-dev and takes an identity "
                          "token, runs on a release tag, signs, attests or publishes", errors)
        with self.subTest(phase='only the development key signs it, for the dev repository'):
            dev_key = 'awskms:///arn:aws:kms:us-east-1:1:alias/tilo-dev-signing'
            for repository, key, token, refused in (
                ("registry.tilo.so/tilo/tilo-vm", dev_key, "tilo-dev-signing", False),
                ("registry.tilo.so/tilo/tilo-host", dev_key, "tilo-dev-signing", True),
                ("registry.tilo.so/tilo/tilo-vm", "awskms:///x/alias/tilo-release-signing",
                 "sts.amazonaws.com", True),
            ):
                root = self.fixture()
                (root / "t.toml").write_text(
                    (root / "t.toml").read_text(encoding="utf-8")
                    + f'\n[[check]]\nname = "sign-host-dev-candidate"\n'
                    f'run = "bash tools/ci/publish/oci-sign.sh {repository} /target/x"\n'
                    'needs = ["seal-host-dev"]\n'
                    f'env = {{ COSIGN_KEY_REF = "{key}", TILO_DEV_SIGNING = "1" }}\n'
                    f'id_token = ["{token}"]\n', encoding="utf-8")
                errors = "\n".join(self.findings(root))
                self.assertEqual("check sign-host-dev-candidate" in errors, refused, (repository, key, errors))
        with self.subTest(phase='a production recipe may not build it'):
            root = self.fixture()
            self.edit(root / "os/Containerfile", "FROM scratch AS public-trust\n",
                      "FROM scratch AS public-trust\nCOPY os/Containerfile.host-dev /x\n")
            self.assertIn("dev-image source Containerfile.host-dev", "\n".join(self.findings(root)))

    def test_missing_package_generator_cannot_skip_parity_verification(self):
        root = self.fixture()
        (root / "os/scripts/builder-packages.py").unlink()
        errors = self.findings(root)
        self.assertEqual(len(errors), 1, errors)
        self.assertIn("os/scripts/builder-packages.py: package generator is missing", errors[0])

    def test_unreadable_package_list_reports_the_input_error_not_package_drift(self):
        for state in ("missing", "directory"):
            with self.subTest(state=state):
                root = self.fixture()
                listing = root / "os/scripts/builder-packages.txt"
                listing.unlink()
                if state == "directory":
                    listing.mkdir()
                errors = self.findings(root)
                self.assertEqual(len(errors), 1, errors)
                self.assertIn("os/scripts/builder-packages.txt: cannot read package list:", errors[0])
                self.assertIn("No such file" if state == "missing" else "Is a directory", errors[0])
                self.assertNotIn("missing: ", errors[0])

    def test_dev_layers_features_and_images_never_reach_production(self):
        with self.subTest(phase='production copy of a dev layer names line why and fix'):
            root = self.fixture()
            containerfile = root / "os/Containerfile"
            self.edit(containerfile, "COPY --from=component-files /image/windows/ /\n",
                      "COPY --from=component-files /image/windows/ /\nCOPY --from=component-files /image/dev-tools/ /\n")
            errors = self.findings(root)
            self.assertEqual(len(errors), 1, errors)
            line = self.line_of(containerfile, "/image/dev-tools/")
            self.assertIn(f"os/Containerfile:{line}: production image build references dev-only layer", errors[0])
            self.assertIn("why:", errors[0])
            self.assertIn("fix: remove it", errors[0])
        with self.subTest(phase='production build of a dev only bin fails'):
            root = self.fixture()
            self.edit(root / "os/image/compile.sh", "--bin tilo-projector ", "--bin tilo-projector --bin tilo-vm ")
            self.assertIn("bin 'tilo-vm'", "\n".join(self.findings(root)))
        with self.subTest(phase='production dev feature fails'):
            root = self.fixture()
            self.edit(root / "os/image/compile.sh", "--bin tilo-projector ",
                      "--bin tilo-projector --features dev-overrides ")
            self.assertIn("dev feature 'dev-overrides'", "\n".join(self.findings(root)))
        with self.subTest(phase='production policy must reject dev repository'):
            root = self.fixture()
            path = root / "os/etc/containers/policy.json"
            policy = json.loads(path.read_text())
            del policy["transports"]["docker"]["registry.tilo.so/tilo/tilo-vm"]
            path.write_text(json.dumps(policy, indent=2))
            self.assertIn("does not reject registry.tilo.so/tilo/tilo-vm", "\n".join(self.findings(root)))
        with self.subTest(phase='production policy must reject integration repository'):
            root = self.fixture()
            path = root / "os/etc/containers/policy.json"
            policy = json.loads(path.read_text())
            policy["transports"]["docker"]["registry.tilo.so/tilo/tilo-ci"] = [{"type": "insecureAcceptAnything"}]
            path.write_text(json.dumps(policy, indent=2))
            self.assertIn("does not reject registry.tilo.so/tilo/tilo-ci", "\n".join(self.findings(root)))
        with self.subTest(phase='dev image tagged as production fails'):
            root = self.fixture()
            workflow = root / ".forgejo/workflows/bad.yml"
            workflow.write_text("jobs:\n  b:\n    steps:\n      - run: |\n"
                                "          podman build --file os/Containerfile.dev \\\n"
                                "            --tag registry.tilo.so/tilo/tilo:latest .\n")
            errors = "\n".join(self.findings(root))
            self.assertIn(".forgejo/workflows/bad.yml:5:", errors)
            self.assertIn("names the production image 'registry.tilo.so/tilo/tilo:latest'", errors)
        with self.subTest(phase='dev image pushed to production fails'):
            root = self.fixture()
            script = root / "os/push-dev.sh"
            script.write_text("#!/bin/sh\n# builds os/Containerfile.dev\n"
                              "podman push localhost/tilo-vm:x docker://registry.tilo.so/tilo/tilo:main\n")
            self.assertIn("os/push-dev.sh:3:", "\n".join(self.findings(root)))


class FinalizeDevImageTests(unittest.TestCase):
    finalize = load("finalize_dev_image_under_test", REPO / "os/scripts/finalize-dev-image.py")

    def test_dev_policy_admits_only_signed_dev_images_on_a_clean_base(self):
        with self.subTest(phase='dev policy admits only the dev repository'):
            production = json.loads((REPO / "os/etc/containers/policy.json").read_text())
            before = json.dumps(production["transports"]["docker"]["registry.tilo.so/tilo/tilo"], sort_keys=True)
            dev = self.finalize.dev_policy(json.loads(json.dumps(production)))
            docker = dev["transports"]["docker"]
            for repository in ("registry.tilo.so/tilo/tilo-vm", "registry.tilo.so/tilo/tilo-vm-ref"):
                self.assertEqual(docker[repository], [{
                    "type": "sigstoreSigned", "keyPath": "/usr/share/tilo/cosign-dev.pub",
                    "signedIdentity": {"type": "matchRepository"}}])
            self.assertEqual(json.dumps(docker["registry.tilo.so/tilo/tilo"], sort_keys=True), before)
            self.assertEqual(dev["default"], production["default"])
        with self.subTest(phase='a base that already admits dev images is refused'):
            policy = {"transports": {"docker": {"registry.tilo.so/tilo/tilo-vm": [{"type": "insecureAcceptAnything"}]}}}
            with self.assertRaises(SystemExit):
                self.finalize.dev_policy(policy)


if __name__ == "__main__":
    unittest.main()
