"""The standalone installer's release on t: every platform's downloads are built and
installed before anything is published, and the real release check refuses an
incomplete, corrupt or (on a tag) unsigned set."""
import hashlib
import sys
import json
import os
from pathlib import Path
import subprocess
import tarfile
import tempfile
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools/ci"))
from imager_preflight import blockers, checks, release_jobs

ASSETS = ROOT / "tools/ci/imager-release/assets.sh"
ARCHES = ("x86_64", "aarch64")


def idle(on):
    """Whether `on` runs when idle, at whatever cadence paces it."""
    return any(word == "idle" or word.startswith("idle:") for word in on)


def release(directory, signed):
    names = []
    for arch in ARCHES:
        names += [f"tilo-installer-linux-{arch}.img.zst"]
        names += [f"tilo-imager-linux-{arch}.{ext}" for ext in ("AppImage", "tar.gz", "flatpak")]
        names += [f"tilo-imager-windows-{arch}.{ext}" for ext in ("exe", "zip")]
        names += [f"tilo-imager-setup-windows-{arch}.exe"]
        names += [f"tilo-imager-macos-{arch}.{ext}" for ext in ("dmg", "zip")]
    for name in names:
        (directory / name).write_bytes(b"fixture")
        (directory / f"{name}.sha256").write_text(f"{hashlib.sha256(b'fixture').hexdigest()}  {name}\n")
        if signed:
            (directory / f"{name}.asc").write_text("signature fixture")
    (directory / "winget").mkdir()
    for name in ("Tilo.Imager.installer.yaml", "Tilo.Imager.yaml", "Tilo.Imager.locale.en-US.yaml"):
        (directory / "winget" / name).write_text("manifest fixture")


def verify(directory, ref=""):
    environment = {**os.environ, "T_REF": ref}
    return subprocess.run(["bash", str(ASSETS), "verify", str(directory)],
                          capture_output=True, text=True, env=environment)


class InstallerPreflight(unittest.TestCase):
    def test_signing_ref_must_match_the_version_used_for_packaging(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = root / "apps/imager/Cargo.toml"
            manifest.parent.mkdir(parents=True)
            manifest.write_text('[package]\nversion = "3.2.1"\n')
            script = root / "tools/ci/imager-release/version.sh"
            script.parent.mkdir(parents=True)
            script.write_bytes(ASSETS.with_name("version.sh").read_bytes())

            def read_version(ref, *mode):
                return subprocess.run(
                    ["bash", "-c", 'source "$0" "$@" && echo "$TILO_VERSION $TILO_INSTALLER_RELEASE_TAG"',
                     script, *mode], env={**os.environ, "T_REF": ref, "TILO_VERSION": "9.9.9"},
                    text=True, capture_output=True)

            self.assertEqual(read_version("").stdout.strip(), "3.2.1 imager-v3.2.1")
            self.assertEqual(read_version("tag:imager-v3.2.1", "require-tag").returncode, 0)
            for ref in ("", "main", "tag:v3.2.1", "tag:imager-v3.2.0"):
                self.assertNotEqual(read_version(ref, "require-tag").returncode, 0, ref)

    def test_only_the_yoga_publisher_needs_the_forge_token(self):
        ref = "tag:vos-2026.12.21.2"
        jobs = release_jobs(checks(), ref)
        self.assertIn("publish-os-release", jobs)
        self.assertIn("os-release-reproduce-lenovo-21n1-oled", jobs)
        self.assertNotIn("publish-site-downloads", jobs)
        issues = blockers(jobs, [], ref, {})
        yoga = "publish-os-release-lenovo-83ed"
        self.assertEqual(issues["missing: REGISTRY_TOKEN"], {yoga})
        self.assertFalse(jobs[yoga].get("id_token"))
        for board in ("lenovo-21n1-lcd", "lenovo-21n1-oled", "dell-xps13-9345"):
            self.assertEqual(jobs[f"publish-os-release-{board}"]["id_token"], ["registry.tilo.so"])

    def test_public_windows_media_have_no_forge_grant_and_still_require_signing(self):
        jobs = checks()
        public = jobs["medium/whpx-public-aarch64"]
        self.assertIn("medium/whpx-public-medium-aarch64", public["needs"])
        self.assertFalse(jobs["medium/whpx-public-medium-aarch64"].get("secrets"))
        self.assertEqual(public["id_token"], ["sts.amazonaws.com"])
        self.assertEqual(jobs["medium/whpx-medium-aarch64"]["secrets"], ["REGISTRY_TOKEN"])

    def test_candidate_needs_the_right_host_for_each_download(self):
        ref = "tag:imager-v0.1.1"
        jobs = release_jobs(checks(), ref)
        self.assertIn("release/windows-x86_64-install", jobs)
        self.assertNotIn("publish-target-policy-aarch64", jobs)
        nodes = [{"health": "healthy", "caps": {"os": host, "arch": arch,
                  "devices": ["/dev/kvm"], "labels": ["disk-100g"],
                  "user_namespaces": host == "linux", "vm": host == "linux"}}
                 for host in ("linux", "macos") for arch in ARCHES
                 if host == "linux" or arch == "aarch64"]
        self.assertFalse(blockers(jobs, nodes, ref, None))
        for node in nodes:
            if node["caps"]["os"] == "macos":
                node["health"] = {"degraded": {"why": "volume full"}}
        stopped = set().union(*blockers(jobs, nodes, ref, None).values())
        self.assertIn("sign/macos-aarch64", stopped)
        self.assertIn("homebrew-cask-x86_64", stopped)
        self.assertNotIn("homebrew-formula-x86_64", stopped)

    def test_nested_installs_and_secret_jobs_need_different_capabilities(self):
        ref = "tag:imager-v0.1.1"
        jobs = release_jobs(checks(), ref)
        cycle = "medium/cycle-erase-x86_64"
        sign = "sign/medium-x86_64"
        selected = {name: jobs[name] for name in (cycle, sign)}
        caps = {"os": "linux", "arch": "x86_64", "devices": ["/dev/kvm"], "labels": ["disk-100g"]}
        nodes = [{"health": "healthy", "caps": caps}]

        def stopped():
            return set().union(*blockers(selected, nodes, ref, None).values())

        caps.update(vm=True, user_namespaces=False)
        self.assertEqual(stopped(), {cycle})
        caps.update(vm=False, user_namespaces=True)
        self.assertEqual(stopped(), {sign})

    def test_an_installer_tag_needs_grants_on_the_same_worker(self):
        ref = "tag:imager-v0.1.1"
        jobs = {"sign": {"secrets": ["KEY", "CERT"], "id_token": ["signer"]}}
        nodes = [{"health": "healthy", "caps": {"os": "linux", "arch": "aarch64",
                  "devices": [], "labels": [label], "vm": True}} for label in ("release", "trusted")]
        key = {"name": "KEY", "value": "private marker", "refs": ["tag:v*"]}
        cert = {"name": "CERT", "repos": ["other"], "refs": ["tag:imager-v*"]}
        config = {"secret": [key, cert]}

        def problems():
            return blockers(jobs, nodes, ref, config)

        self.assertIn("not granted to tilo on this tag: KEY", problems())
        self.assertIn("not granted to tilo on this tag: CERT", problems())
        self.assertIn("identity token unavailable for signer", problems())
        self.assertNotIn("private marker", str(problems()))
        key["refs"] = [ref]
        cert["repos"] = ["tilo"]
        config["oidc"] = {"audiences": [{"name": "signer", "refs": ["tag:imager-v*"], "nodes": ["trusted"]}]}
        self.assertTrue(problems())
        nodes[0]["caps"]["labels"].append("trusted")
        self.assertFalse(problems())


class InstallerRelease(unittest.TestCase):
    def test_install_and_package_share_a_disk_and_both_gate_the_bundle(self):
        found = checks()
        for arch in ARCHES:
            disk = f"medium/disk-{arch}"
            package = f"release/medium-{arch}"
            cycle = f"medium/cycle-{arch}"
            self.assertIn(f"medium/target-{arch}", found[disk]["needs"])
            self.assertIn(disk, found[f"medium/imager-{arch}"]["needs"])
            self.assertIn(disk, found[package]["needs"])
            self.assertIn(package, found[f"sign/medium-{arch}"]["needs"])
            for mode in ("erase", "prepared-alongside", "guided-alongside"):
                guest = f"medium/cycle-{mode}-{arch}"
                self.assertIn(guest, found[cycle]["needs"])
                self.assertIn(disk, found[guest]["needs"])
                self.assertNotIn(package, found[guest]["needs"])
            self.assertNotIn(package, found[cycle]["needs"])
            gates = found[f"publish-internal-bundle-{arch}"]["needs"]
            self.assertIn(package, gates)
            packaged = found[f"release/internal-cycle-{arch}"]["needs"]
            self.assertIn(package, packaged)
            self.assertIn(f"sign/linux-{arch}", packaged)
            for other in ARCHES:
                self.assertIn(f"medium/cycle-{other}", gates)
                proof = f"release/internal-cycle-{other}"
                self.assertIn(proof, gates)
                self.assertIn(proof, found["publish-github-release"]["needs"])

    def test_linux_release_needs_a_completed_rehearsal_of_this_bundle(self):
        found = checks()
        verify = ROOT / "tools/ci/linux-imager/verify-rehearsal.py"
        tag = "imager-v1.2.3"
        for arch in ARCHES:
            rehearsal = f"release/internal-rehearsal-{arch}"
            self.assertIn(rehearsal, found[f"release/linux-{arch}"]["needs"])
            self.assertIn(f"release/medium-{arch}", found[rehearsal]["needs"])
            self.assertNotIn("secrets", found[rehearsal])
            with self.subTest(arch=arch), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                catalog = root / "catalog.json"
                entry = dict(arch=arch, purpose="tilo-internal-installer", release_id=tag, manifest_sha256="a" * 64)
                catalog.write_text(json.dumps(dict(tag=tag, releases=[entry])))
                inputs = dict(architecture=arch, release_tag=tag, scenario="round-trip", manifest_sha256="a" * 64)
                verdict = dict(phase="done", scenario="round-trip", exit_status=0)

                def check(bundle, outcome):
                    (root / "01-inputs.json").write_text(json.dumps(bundle))
                    (root / "verdict.json").write_text(json.dumps(outcome))
                    return subprocess.run(["python3", "-I", verify, arch, tag, catalog, root],
                                          capture_output=True, text=True)

                result = check(inputs, verdict)
                self.assertEqual(result.returncode, 0, result.stderr)
                for change in (dict(architecture="other"), dict(release_tag="imager-v1.2.2"),
                               dict(manifest_sha256="b" * 64), dict(scenario="remove")):
                    self.assertNotEqual(check(inputs | change, verdict).returncode, 0)
                for change in (dict(phase="installer"), dict(exit_status=1), dict(scenario="remove")):
                    self.assertNotEqual(check(inputs, verdict | change).returncode, 0)

    def test_tagged_cycle_passes_the_packaged_executable_to_every_scenario(self):
        for arch in ARCHES:
            with self.subTest(arch=arch), tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                dev = root / "os/dev"
                dev.mkdir(parents=True)
                for script in ("ci-internal-install-cycle.sh", "fedora-cloud-base.sh"):
                    (dev / script).write_bytes((ROOT / "os/dev" / script).read_bytes())
                # Record the handoff at the VM boundary, before the driver deletes its executable.
                driver = dev / "test-internal-install-cycle.sh"
                driver.write_text("""#!/usr/bin/env python3
from pathlib import Path
import sys
args = sys.argv[1:]
assert "--install-proof" not in args
assert "--require-guided" in args
assert args[args.index("--prepared-dir") + 1] == "retained"
print(args[args.index("--scenario") + 1], Path(args[args.index("--imager") + 1]).read_text())
""")
                driver.chmod(0o755)
                tag = "imager-v1.2.3"
                env = dict(os.environ, T_REF=f"tag:{tag}", TILO_VM_ARCH=arch, SCENARIO="all",
                           TILO_INTERNAL_CYCLE_RELEASE_TAG=tag, TILO_INTERNAL_CYCLE_STORAGE_ROOT=str(root))
                out = root / "evidence"

                def run():
                    return subprocess.run(["bash", dev / "ci-internal-install-cycle.sh", root, out, root, "retained"],
                                          env=env, capture_output=True, text=True)

                (root / "bundle").mkdir()
                manifest = root / f"bundle/tilo-internal-installer-{arch}.json"
                other = next(value for value in ARCHES if value != arch)
                manifest.write_text(json.dumps(dict(release_id=tag, architecture=other)))
                self.assertIn("wrong release bundle", run().stderr)
                manifest.write_text(json.dumps(dict(release_id=tag, architecture=arch)))
                base = f"tilo-imager-linux-{arch}"
                binary = root / "tilo-imager-bin"
                binary.write_text(arch)
                package = root / f"{base}.tar.gz"
                with tarfile.open(package, "w:gz") as archive:
                    archive.add(binary, arcname=f"{base}/tilo-imager-bin")
                (root / f"{base}.tar.gz.asc").write_text("signature fixture")
                receipt = root / f"{base}.tar.gz.sha256"
                receipt.write_text(f"{hashlib.sha256(binary.read_bytes()).hexdigest()}  {binary.name}\n")
                self.assertIn("wrong package checksum", run().stderr)
                receipt.write_text(f"{hashlib.sha256(package.read_bytes()).hexdigest()}  {package.name}\n")
                result = run()
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertCountEqual([line for line in result.stdout.splitlines() if line.endswith(f" {arch}")],
                                      [f"{name} {arch}" for name in
                                       ("round-trip", "remove", "interrupt-resume", "boot-next-busy")])

    def test_packaging_refuses_a_substituted_disk_or_hardware_record(self):
        arch = os.uname().machine
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            disk = root / "disk.qcow2"
            hardware = root / "disk.qcow2.hardware.json"
            source = {
                "architecture": arch,
                "source_image_digest": "sha256:" + "a" * 64,
                "medium_file": disk.name,
                "medium_sha256": hashlib.sha256(b"original").hexdigest(),
                "media_provenance_sha256": hashlib.sha256(b"record").hexdigest(),
            }
            (root / "source.json").write_text(json.dumps(source))
            for replaced in (disk, hardware):
                with self.subTest(file=replaced.name):
                    disk.write_bytes(b"original")
                    hardware.write_bytes(b"record")
                    replaced.write_bytes(b"substitute")
                    # A checksum regenerated after substitution cannot override provenance.
                    digest = hashlib.sha256(disk.read_bytes()).hexdigest()
                    (root / "disk.qcow2.sha256").write_text(f"{digest}  disk.qcow2\n")
                    result = subprocess.run(
                        ["bash", ROOT / "tools/ci/publish/installer-release-medium.sh",
                         "--package", arch, root, root / "package"],
                        capture_output=True, text=True,
                    )
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn("source.json does not match", result.stderr)

    def test_mac_jobs_pass_artifacts_across_separate_host_directories(self):
        jobs = checks()
        for arch in ARCHES:
            with self.subTest(arch=arch), tempfile.TemporaryDirectory(prefix="Mac jobs ") as directory:
                root = Path(directory)

                def put(name, contents):
                    path = root / name
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_text(contents)

                # Run the actual t commands and tag guard. Stand in only for the
                # Mac tools, passing the input bytes through each handoff.
                for name in ("tools/ci/macos/installer-job.sh", "tools/ci/imager-release/version.sh",
                             "apps/imager/Cargo.toml"):
                    put(name, (ROOT / name).read_text())
                put("tools/ci/macos/build-imager.sh",
                    'set -eu; mkdir -p "$2"; cp "$TILO_RELEASE_CATALOG" "$2/imager"')
                put("apps/imager/packaging/package-macos.sh",
                    'set -eu; mkdir -p "$3"; cp "$2" "$3/tilo-imager-macos-$1.dmg"')
                put("apps/imager/packaging/macos/verify-dmg.sh",
                    'set -eu; mkdir -p "$3"; cp "$2" "$3/verified"')
                put("tools/ci/macos/sign-imager.sh",
                    'set -eu; cmp "$2/imager" "$3/tilo-imager-macos-$1.dmg"; mkdir -p "$4"; cp "$2/imager" "$4/signed"')

                def run(stage, needs, ref="", success=True):
                    job = root / stage
                    out = job / "upper"
                    out.mkdir(parents=True, exist_ok=True)
                    given = job / "given-target"
                    if not given.exists():
                        given.symlink_to(root / needs)
                    env = dict(PATH=os.environ["PATH"], CARGO_TARGET_DIR=str(out), T_REF=ref)
                    result = subprocess.run(jobs[f"{stage}/macos-{arch}"]["run"], shell=True, cwd=root,
                                            env=env, capture_output=True, text=True)
                    self.assertEqual(result.returncode == 0, success, result.stderr)
                    return out / "macos" / arch

                put(f"build/macos/{arch}/build/imager", arch)
                run("package", "build")
                installed = run("install", "package/upper")
                self.assertEqual((installed / "install/verified").read_text(), arch)
                put("catalog/imager-release/catalog/tilo-installer-catalog-v2.json", "tag media")
                run("release", "catalog")
                run("sign", "release/upper", success=False)
                version = tomllib.loads((root / "apps/imager/Cargo.toml").read_text())["package"]["version"]
                signed = run("sign", "release/upper", f"tag:imager-v{version}")
                self.assertEqual((signed / "signed/signed").read_text(), "tag media")

    def test_every_platform_is_built_and_installed_before_a_tag_publishes(self):
        found = checks()
        for arch in ARCHES:
            for platform in ("linux", "flatpak", "windows", "macos"):
                self.assertIn(f"package/{platform}-{arch}", found["release-assets/imager"]["needs"])
            self.assertIn(f"medium/imager-{arch}", found["release-assets/imager"]["needs"])
            for kind in ("linux", "flatpak"):
                package = f"package/{kind}-{arch}"
                release = f"release/{kind}-{arch}"
                self.assertIn(package, found[f"install/linux-{arch}"]["needs"])
                self.assertNotIn("secrets", found[package])
                self.assertEqual(["tag:imager-v*"], found[release]["on"])
                self.assertIn(release, found[f"sign/linux-{arch}"]["needs"])
                self.assertIn("release-catalog/imager", found[release]["needs"])
            self.assertNotIn("secrets", found[f"release/flatpak-{arch}"])
            self.assertIn(f"release/medium-{arch}", found["release-catalog/imager"]["needs"])
            for platform in ("windows", "macos"):
                self.assertEqual(["tag:imager-v*"], found[f"release/{platform}-{arch}"]["on"])
                self.assertIn("release-catalog/imager", found[f"release/{platform}-{arch}"]["needs"])
                self.assertEqual([f"release/{platform}-{arch}"], found[f"sign/{platform}-{arch}"]["needs"])
        publish = found["publish-github-release"]
        self.assertEqual(["tag:imager-v*"], publish["on"])
        for arch in ARCHES:
            for gate in (f"release/install/linux-{arch}", f"sign/linux-{arch}",
                         f"sign/windows-{arch}", f"sign/macos-{arch}", f"sign/medium-{arch}"):
                self.assertIn(gate, publish["needs"])
            install = found[f"release/install/linux-{arch}"]
            self.assertEqual([f"sign/linux-{arch}"], install["needs"])
            self.assertIn(f"/target/linux/{arch}/signed", install["run"])
            self.assertEqual(["tag:imager-v*"], install["on"])
        self.assertIn("release/windows-x86_64-install", publish["needs"])
        windows = found["release/windows-x86_64-install"]
        self.assertEqual(["sign/windows-x86_64"], windows["needs"])
        self.assertIn("/target/windows/x86_64/signed", windows["run"])
        # The dry run never waits on a tag's signing; the tag gathers the signed set itself.
        self.assertTrue(idle(found["release-assets/imager"]["on"]), found["release-assets/imager"]["on"])
        for surface in ("publish-winget", "publish-homebrew-tap"):
            self.assertIn("publish-github-release", found[surface]["needs"])
            self.assertEqual(["tag:imager-v*"], found[surface]["on"])
        # Main's newest head builds every download: a break shows the day it happens.
        for name in ("package/linux-x86_64", "build/windows-x86_64", "release-assets/imager"):
            self.assertTrue(idle(found[name]["on"]), found[name]["on"])

    def test_the_release_check_refuses_what_a_person_should_not_download(self):
        with tempfile.TemporaryDirectory() as temp:
            assets = Path(temp)
            release(assets, signed=False)
            with self.subTest(phase="main's dry run takes the complete unsigned set"):
                good = verify(assets)
                self.assertEqual(0, good.returncode, good.stderr)
            with self.subTest(phase="a tag refuses an unsigned Linux download"):
                unsigned = verify(assets, "tag:imager-v1.2.3")
                self.assertNotEqual(0, unsigned.returncode)
                self.assertIn("missing release signature", unsigned.stderr)
            required = assets / "tilo-imager-macos-aarch64.dmg"
            with self.subTest(phase="a missing download is refused"):
                required.unlink()
                missing = verify(assets)
                self.assertNotEqual(0, missing.returncode)
                self.assertIn("missing release artifact: tilo-imager-macos-aarch64.dmg", missing.stderr)
            with self.subTest(phase="a download whose bytes changed is refused"):
                required.write_bytes(b"corrupt")
                corrupt = verify(assets)
                self.assertNotEqual(0, corrupt.returncode)
                self.assertIn("invalid release digest", corrupt.stderr)
        with tempfile.TemporaryDirectory() as temp:
            assets = Path(temp)
            release(assets, signed=True)
            with self.subTest(phase="a tag takes the complete signed set"):
                signed = verify(assets, "tag:imager-v1.2.3")
                self.assertEqual(0, signed.returncode, signed.stderr)


if __name__ == "__main__":
    unittest.main()
