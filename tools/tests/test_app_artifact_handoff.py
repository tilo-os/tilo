#!/usr/bin/env python3
"""Run the real shell packaging -> workflow upload -> collection assembly path.

Only compilation/ELF/cryptographic executables are fixtures. This proves artifact
layout and transport completeness, not native compilation or signature validity.
"""
import glob
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tarfile
import tempfile
import tomllib
import unittest
from hang import HANG_BOUND


ROOT = Path(__file__).resolve().parents[2]
# The native app the packaging tests pack.
PHONE = ROOT / "crates/desktop/phone"
# The surface the fixture's app commits beside its manifest.
SURFACE = '{"resources": [], "version": 1}\n'


class AppArtifactHandoffTests(unittest.TestCase):
    def setUp(self):
        for tool in ("bash", "jq", "tar", "sha256sum", "python3"):
            self.assertIsNotNone(shutil.which(tool), f"{tool} is required for the artifact handoff test")
        self.temp = tempfile.TemporaryDirectory(prefix="tilo-app-handoff-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        for relative in (
            "dist/apps/package-apps.sh", "dist/apps/assemble-collection.sh",
            "os/scripts/bake-runtime-bundle.sh", "tools/apps/app_release.py",
            "os/scripts/collect-runtime-dependencies.py",
            "os/scripts/verify-runtime-bundle-closure.sh",
            "os/scripts/stamp-runtime.sh", "tools/apps/stage_sdk_services.py",
            "os/usr/share/tilo/system-interfaces.toml",
            "tools/apps/pack-runtime-package.sh", "tools/apps/language_packs.py",
            "tools/apps/runtime_packages.sh",
            "tools/ci/__init__.py", "tools/ci/workspace_graph.py",
            "tools/apps/assemble_app_collection.py",
            "crates/core/tilo-app-package/max-app-bytes",
            "tools/apps/dev_app_versions.py", "dist/apps/app-collections.toml", ".cargo/config.toml", "tools/apps/app_package_isa.py",
        ):
            self.write(relative, (ROOT / relative).read_text())
        # The native app the fixture tree packs: the phone app, as an app under apps/, with the
        # surface its directory commits.
        for name in ("Cargo.toml", "tilo-app.toml"):
            self.write(f"apps/phone/{name}", (PHONE / name).read_text())
        self.write("apps/phone/surface.json", SURFACE)
        # The fixture tree holds no tilolang packages, so the collections name only its native app.
        collections = self.root / "dist/apps/app-collections.toml"
        named = re.sub(r'"tl-[a-z-]+"(, )?', "", collections.read_text())
        collections.write_text(named.replace(
            "[collections.default]\ninclude = [", '[collections.default]\ninclude = ["phone"', 1))
        self.write("bin/cargo", """#!/usr/bin/env -S python3 -S
import json, os, pathlib, sys, tomllib
arch = os.environ['FIXTURE_ARCH']
config = tomllib.loads(pathlib.Path('.cargo/config.toml').read_text())
key = f'cfg(all(target_arch = "{arch}", target_os = "linux"))'
expected = config['target'][key]['rustflags']
actual = os.environ['CARGO_ENCODED_RUSTFLAGS'].split(chr(31))
assert actual == expected, (actual, expected)
with open(os.environ['FIXTURE_CARGO_LOG'], 'a') as log:
    log.write(json.dumps({'args': sys.argv[1:], 'flags': actual}) + '\\n')
""")
        self.write("bin/rustc", "#!/bin/sh\nprintf '%s\\n' \"$FIXTURE_STDLIB\"\n")
        self.write("tools/font-catalog.py", """#!/usr/bin/env -S python3 -S
import os, pathlib, sys
a = sys.argv[1:]
assert a[-2:] == ['--scope', 'product']
if a[0] == 'prepare':
    if os.environ.get('FIXTURE_INVALID_FONTS'):
        raise SystemExit('invalid product font catalog')
    out = pathlib.Path(a[2]); out.mkdir(parents=True)
    (out/'manifest.toml').write_text('fixture product manifest')
    (out/'fixture.ttf').write_bytes(b'product font payload')
elif a[0] == 'verify':
    root = pathlib.Path(a[1])
    assert (root/'manifest.toml').read_text() == 'fixture product manifest'
    assert (root/'fixture.ttf').read_bytes() == b'product font payload'
else:
    raise SystemExit('unexpected font fixture invocation')
""")
        self.write("bin/uname", "#!/bin/sh\nprintf '%s\\n' \"$FIXTURE_ARCH\"\n")
        self.write("stdlib/libstd-fixture.so", "\x7fELF fixture standard library")
        self.write("native/libc.so.6", "\x7fELF fixture native dependency")
        self.write("keyboard/libxkbcommon.so.0", "\x7fELF fixture default keyboard library")
        self.write("bin/pkg-config", """#!/usr/bin/env -S python3 -S
import pathlib, sys
assert sys.argv[1:] == ['--variable=libdir', 'xkbcommon']
print(pathlib.Path('keyboard').resolve())
""")
        self.write("bin/ldd", """#!/usr/bin/env -S python3 -S
import pathlib, sys
dependency = pathlib.Path('native/libc.so.6').resolve()
for object in sys.argv[1:]:
    assert pathlib.Path(object).is_file()
    print(f'{object}:')
    print(f'libc.so.6 => {dependency} (0x1000)')
""")
        self.write("bin/readelf", """#!/usr/bin/env -S python3 -S
import os, pathlib, sys
object = pathlib.Path(sys.argv[-1])
assert object.read_bytes().startswith(b'\\x7fELF')
if sys.argv[1] == '-lW':
    loader = 'lib64/ld-linux-x86-64.so.2' if os.environ['FIXTURE_ARCH'] == 'x86_64' else 'lib/ld-linux-aarch64.so.1'
    print(f'      [Requesting program interpreter: /{loader}]')
elif object.name != 'libc.so.6':
    print(' 0x0000000000000001 (NEEDED) Shared library: [libc.so.6]')
""")
        self.write("os/scripts/build-thin-apps.sh", """#!/bin/bash
set -euo pipefail
[[ "$BUILD_PACKAGES" == tilo-phone ]]
[[ " $INCLUDE_PACKAGES " == *" tilo-phone "* ]]
cargo build --locked --profile thin-app -p runtime-dylib -p tilo-phone
mkdir -p target/thin-app
python3 - <<'ELF'
import os, pathlib
header = bytearray(64)
header[:6] = bytes([127, 69, 76, 70, 2, 1])
header[18:20] = (62 if os.environ['FIXTURE_ARCH'] == 'x86_64' else 183).to_bytes(2, 'little')
pathlib.Path('target/thin-app/tilo-phone').write_bytes(header)
ELF
chmod +x target/thin-app/tilo-phone
printf '\\177ELF fixture runtime dylib' > target/thin-app/libruntime_dylib.so
printf '\\177ELF fixture typst engine' > target/thin-app/libtilo_typst_engine.so
printf 'libtilo_typst_engine.so\\n' > target/thin-app/runtime-engines
""")
        self.write("os/scripts/verify-elf-hardening.sh", "#!/bin/bash\nset -euo pipefail\nfor f; do test -x \"$f\"; done\n")
        self.write("target/release/tilo-runtime-bundle", """#!/usr/bin/env -S python3 -S
import pathlib, shutil, sys
a = sys.argv[1:]
if a[:2] == ['key', 'generate']:
    pathlib.Path(a[a.index('--out')+1]).write_text('PRIVATE_TEST_IDENTITY')
elif a[:2] == ['key', 'pubkey']:
    print('ab'*32)
elif a[0] == 'build':
    version = a[a.index('--release')+1] + '+native.' + 'ab'*16
    out = pathlib.Path(a[a.index('--out-root')+1]) / version; out.mkdir(parents=True)
    arch = a[a.index('--arch')+1]
    (out/'bundle.toml').write_text(f'version = "{version}"\\narch = "{arch}"\\nroot_hash = "'+'cd'*32+'"\\n')
    (out/'lib').mkdir(); (out/'lib/runtime.so').write_bytes(b'runtime payload')
    # The loader at its interpreter path, answering the closure check's --list.
    loader = out/'lib'/('lib64/ld-linux-x86-64.so.2' if arch == 'x86_64' else 'lib/ld-linux-aarch64.so.1')
    loader.parent.mkdir(parents=True)
    loader.write_text('#!/usr/bin/env -S python3 -S\\nimport sys\\na = sys.argv[1:]\\n'
                      "assert a[:2] == ['--inhibit-cache', '--library-path'] and a[3] == '--list', a\\n"
                      "print(f'\\\\tlibc.so.6 => {a[2]}/libc.so.6 (0x1000)')\\n")
    loader.chmod(0o755)
    for index, argument in enumerate(a):
        if argument == '--include':
            source = pathlib.Path(a[index+1])
            if source.is_dir():
                shutil.copytree(source, out/'lib'/source.name)
            else:
                shutil.copyfile(source, out/'lib'/source.name)
    pathlib.Path(a[a.index('--version-out')+1]).write_text(version + '\\n')
elif a[0] == 'verify':
    assert (pathlib.Path(a[1])/'bundle.toml').is_file()
else:
    raise SystemExit('unexpected runtime fixture invocation')
""")
        self.write("target/release/tilo-app-package", """#!/usr/bin/env -S python3 -S
import pathlib, sys, os, tomllib
a = sys.argv[1:]
runtime = 'tilo-runtime/2026.07+native.' + 'ab'*16
if a[0] == 'pack':
    manifest = tomllib.loads(pathlib.Path(a[a.index('--manifest')+1]).read_text())
    arch = os.environ['FIXTURE_ARCH']
    if manifest['package']['kind'] == 'runtime':
        assert manifest['package']['provides'] == runtime, manifest
        assert (pathlib.Path(a[a.index('--payload')+1])/'bundle.toml').is_file()
        pathlib.Path(a[a.index('--output')+1]).write_bytes(b'r' * 64)
    else:
        assert manifest['package']['isa'] == {arch: 'v3' if arch == 'x86_64' else 'armv8-a'}
        assert manifest['package']['runtime'] == runtime, manifest
        assert manifest['sandbox']['services']['identity'] == 'optional@{}'.format(tomllib.loads(pathlib.Path('os/usr/share/tilo/system-interfaces.toml').read_text())['interfaces']['runtime']), manifest
        payload = pathlib.Path(a[a.index('--payload')+1])
        output = pathlib.Path(a[a.index('--output')+1])
        output.write_bytes((payload/'bin/tilo-phone').read_bytes())
        # The surface the payload root carries, kept for the test to read.
        surface = payload/'surface.json'
        if surface.is_file():
            kept = pathlib.Path(os.environ['FIXTURE_SURFACES'])
            kept.mkdir(exist_ok=True)
            (kept/(output.name + '.surface')).write_bytes(surface.read_bytes())
elif a[0] == 'split':
    tapp = pathlib.Path(a[1]); out = pathlib.Path(a[a.index('--out')+1])
    out.mkdir(parents=True, exist_ok=True)
    (out/tapp.name).write_bytes(b'thin')
    (out/('ef'*32 + '.blob')).write_bytes(b'runtime payload')
elif a[0] == 'verify':
    assert len(pathlib.Path(a[-1]).read_bytes()) == 64
elif a[0] == 'compress':
    pathlib.Path(a[a.index('--output')+1]).write_bytes(b'z' * 24)
else:
    raise SystemExit('unexpected tapp fixture invocation')
""")
        self.env = dict(os.environ, PATH=str(self.root / "bin") + os.pathsep + os.environ["PATH"],
                        FIXTURE_CARGO_LOG=str(self.root / "cargo.log"),
                        FIXTURE_STDLIB=str(self.root / "stdlib"), TILO_RELEASE_APPS="phone",
                        FIXTURE_SURFACES=str(self.root / "packed-surfaces"),
                        SOURCE_DATE_EPOCH="123", GITHUB_SHA="1" * 40)
        for name in ("CARGO_TARGET_DIR", "TILO_APP_RELEASE_OUT", "TAPP_PUBLISHER_IDENTITY_FILE",
                     "RUNTIME_BUNDLE_IDENTITY_FILE", "TRUST_LIST", "MAX_TAPP_BYTES",
                     "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_TARGET"):
            self.env.pop(name, None)

    def write(self, relative, content):
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8", newline="\n")
        path.chmod(0o755)

    def command(self, *command, env=None):
        result = subprocess.run(command, cwd=self.root, env=env or self.env,
                                text=True, capture_output=True, timeout=HANG_BOUND)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return result

    # Build inputs are checked before pack, and a failure names the app: one test per way it
    # can go wrong, each on a fresh fixture tree.
    def test_a_pack_failure_keeps_its_status_and_names_the_app(self):
        self.env["FIXTURE_ARCH"] = "x86_64"
        self.write("target/release/tilo-app-package", """#!/bin/sh
if [ "$1" = pack ]; then
echo 'application tapp is too large' >&2
exit 37
fi
echo 'verify must not run' >&2
exit 99
""")
        result = subprocess.run(["bash", "dist/apps/package-apps.sh"],
                                cwd=self.root, env=self.env, text=True,
                                capture_output=True, timeout=HANG_BOUND)
        self.assertEqual(result.returncode, 37, result.stdout + result.stderr)
        self.assertIn("packing app=phone binary=", result.stdout)
        self.assertIn("application tapp is too large", result.stderr)
        self.assertIn("pack failed: app=phone output=", result.stderr)
        self.assertIn("phone-0.1.0-x86_64.tapp", result.stderr)
        self.assertIn("exit_status=37 binary_bytes=64 limit=8388608", result.stderr)
        self.assertNotIn("verify must not run", result.stderr)
        self.assertNotIn("packed app=", result.stdout)

    def test_a_missing_source_isa_is_staged_before_pack_on_both_architectures(self):
        manifest = self.root / "apps/phone/tilo-app.toml"
        manifest.write_text(re.sub(r'\[package\.isa\]\s*x86_64 = "v3"\s*',
                                   '', manifest.read_text()))
        for architecture in ("x86_64", "aarch64"):
            self.env["FIXTURE_ARCH"] = architecture
            self.command("bash", "dist/apps/package-apps.sh")

    def test_a_wrong_architecture_payload_is_rejected_before_pack(self):
        self.env["FIXTURE_ARCH"] = "aarch64"
        self.write("os/scripts/build-thin-apps.sh",
                   (self.root / "os/scripts/build-thin-apps.sh").read_text().replace(
                       "62 if os.environ['FIXTURE_ARCH'] == 'x86_64' else 183", "62"))
        result = subprocess.run(["bash", "dist/apps/package-apps.sh"], cwd=self.root,
                                env=self.env, text=True, capture_output=True, timeout=HANG_BOUND)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("expected a 64-bit little-endian aarch64 ELF", result.stderr)
        self.assertFalse(list((self.root / "dist/app-release/tapp").glob("*.tapp")))

    def test_an_unrecorded_compiler_override_fails_before_the_build(self):
        for key, value in (("RUSTFLAGS", "-C target-cpu=native"),
                           ("CARGO_ENCODED_RUSTFLAGS", "-C\x1ftarget-cpu=native"),
                           ("CARGO_BUILD_TARGET", "aarch64-unknown-linux-gnu")):
            with self.subTest(key=key):
                env = dict(self.env, FIXTURE_ARCH="x86_64", **{key: value})
                result = subprocess.run(["bash", "dist/apps/package-apps.sh"], cwd=self.root,
                                        env=env, text=True, capture_output=True, timeout=HANG_BOUND)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(f"{key} overrides", result.stderr)
                self.assertFalse((self.root / "cargo.log").exists())

    def test_an_edited_cpu_or_feature_policy_is_rejected_by_the_helper(self):
        config = self.root / ".cargo/config.toml"
        original = config.read_text()
        for arch, cpu in (("x86_64", "x86-64-v3"), ("aarch64", "generic")):
            for replacement in ('"-C", "target-cpu=native",',
                                f'"-C", "target-cpu={cpu}", "-C", "target-feature=+aes",'):
                with self.subTest(arch=arch, replacement=replacement):
                    config.write_text(original.replace(f'"-C", "target-cpu={cpu}",', replacement))
                    result = subprocess.run([
                        "python3", "tools/apps/app_package_isa.py", "flags", "--root", str(self.root),
                        "--arch", arch], cwd=self.root, env=self.env,
                        text=True, capture_output=True, timeout=HANG_BOUND)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn("unaudited", result.stderr)
                    self.assertEqual(result.stdout, "")

    def test_a_release_tapp_carries_the_apps_committed_surface(self):
        self.env["FIXTURE_ARCH"] = "x86_64"
        self.command("bash", "dist/apps/package-apps.sh")
        packed = list((self.root / "packed-surfaces").glob("phone-*-x86_64.tapp.surface"))
        self.assertEqual(len(packed), 1, "the phone tapp's payload has a surface.json")
        self.assertEqual(packed[0].read_bytes(),
                         SURFACE.encode())

    def test_native_outputs_keep_audited_flags_through_upload_and_assembly(self):
        with self.subTest(phase='encoded output retains every audited target flag'):
            self.doCleanups()
            self.setUp()
            config = tomllib.loads((self.root / ".cargo/config.toml").read_text())
            for arch in ("x86_64", "aarch64"):
                with self.subTest(arch=arch):
                    result = self.command("python3", "tools/apps/app_package_isa.py", "flags",
                                          "--root", str(self.root), "--arch", arch)
                    flags = result.stdout.removesuffix("\n").split("\x1f")
                    key = f'cfg(all(target_arch = "{arch}", target_os = "linux"))'
                    self.assertEqual(flags, config["target"][key]["rustflags"])
                    for required in ("force-frame-pointers=yes", "relro-level=full",
                                     "link-arg=-Wl,-z,noexecstack", "--remap-path-prefix=/build=."):
                        self.assertIn(required, flags)
        with self.subTest(phase='native outputs survive actual upload selection and collection assembly'):
            self.doCleanups()
            self.setUp()
            for architecture in ("x86_64", "aarch64"):
                with self.subTest(architecture=architecture):
                    self.env["FIXTURE_ARCH"] = architecture
                    result = self.command("bash", "dist/apps/package-apps.sh")
                    self.assertIn("packing app=phone binary=", result.stdout)
                    self.assertIn("binary_bytes=64", result.stdout)
                    self.assertIn("packed app=phone output=", result.stdout)
                    self.assertIn("tapp_bytes=64 limit=8388608", result.stdout)
                    calls = [json.loads(line) for line in (self.root / "cargo.log").read_text().splitlines()]
                    # The packing tools build in the release profile.
                    self.assertIn(["--profile", "release"], [
                        call["args"][index:index + 2] for call in calls
                        for index, arg in enumerate(call["args"]) if arg == "--profile"])
                    self.assertTrue(any("thin-app" in call["args"] for call in calls))
                    out = self.root / "dist/app-release"
                    artifact = self.root / "download" / architecture
                    artifact.mkdir(parents=True)
                    # What a release transports from the signed tree: the packages,
                    # the runtime they name, and the index and checksums. `work/`
                    # holds the identities the pack used and never ships.
                    patterns = [
                        "tapp/*.tapp",
                        "runtime/**",
                        "runtime-package/**",
                        "SHA256SUMS",
                        "index.json",
                        "tilo-app-package",
                    ]
                    for pattern in patterns:
                        for name in glob.glob(str(out / pattern), recursive=True):
                            source = Path(name)
                            if source.is_file():
                                target = artifact / source.relative_to(out)
                                target.parent.mkdir(parents=True, exist_ok=True)
                                shutil.copyfile(source, target)
                    abi = "2026.07+native." + "ab" * 16
                    self.assertTrue((artifact / "runtime/tilo-runtime" / abi / "bundle.toml").is_file(),
                                    "workflow did not transport the produced runtime")
                    self.assertTrue((artifact / "runtime/tilo-runtime" / abi / "lib/libxkbcommon.so.0").is_file(),
                                    "a partial phone release omitted the default SDK keyboard dependency")
                    self.assertTrue((artifact / "runtime/tilo-runtime" / abi / "lib/libtilo_typst_engine.so").is_file(),
                                    "a partial phone release omitted a runtime engine")
                    self.assertTrue((artifact / f"runtime-package/runtime-0.1.0-{architecture}.tapp").is_file(),
                                    "workflow did not transport the runtime package")
                    self.assertTrue(list((artifact / "runtime-package").glob("*.blob")),
                                    "workflow did not transport the runtime's payload objects")
                    index = json.loads((out / "index.json").read_text())
                    self.assertEqual({app["runtime"] for app in index["apps"]}, {"tilo-runtime/" + abi})
                    self.assertEqual((artifact / "runtime/runtime-bundle-publisher.hex").read_text().strip(), "ab" * 32)
                    sums = self.command("bash", "-c", 'cd "$1" && sha256sum --check --strict SHA256SUMS',
                                        "verify-download", str(artifact))
                    self.assertIn("runtime-bundle-publisher.hex: OK", sums.stdout)
                    for file in artifact.rglob("*"):
                        if file.is_file():
                            self.assertNotIn(b"PRIVATE_TEST_IDENTITY", file.read_bytes())
                    collection = self.root / "dist" / f"collection-{architecture}"
                    env = dict(self.env, TILO_APP_COLLECTION_PLAN=str(out / "plan.json"),
                               TILO_APP_ARCH=architecture, TILO_APP_TAPP_DIR=str(artifact / "tapp"),
                               TILO_APP_RUNTIME_DIR=str(artifact / "runtime"),
                               TILO_APP_COLLECTION_OUT=str(collection))
                    calls_before = (self.root / "cargo.log").read_text()
                    self.command("bash", "dist/apps/assemble-collection.sh", env=env)
                    self.assertEqual((self.root / "cargo.log").read_text(), calls_before,
                                     "collection assembly invoked Cargo")
                    manifest = json.loads((collection / "index.json").read_text())
                    self.assertEqual(manifest["runtime"]["publisher"], "ab" * 32)
                    self.assertEqual(manifest["architecture"], architecture)
                    self.command("bash", "-c", 'cd "$1" && sha256sum --check --strict SHA256SUMS',
                                 "verify-collection", str(collection))
                    archive = collection / f"tilo-apps-{architecture}.tar.gz"
                    first = hashlib.sha256(archive.read_bytes()).hexdigest()
                    self.command("bash", "dist/apps/assemble-collection.sh", env=env)
                    self.assertEqual(hashlib.sha256(archive.read_bytes()).hexdigest(), first)
                    with tarfile.open(out / f"tilo-apps-{architecture}.tar.gz") as bundle:
                        self.assertIn("runtime/runtime-bundle-publisher.hex", bundle.getnames())
                        self.assertNotIn("work", bundle.getnames())

    def test_missing_signed_native_dependency_fails_before_app_pack(self):
        self.env["FIXTURE_ARCH"] = "x86_64"
        tool = self.root / "target/release/tilo-runtime-bundle"
        tool.write_text(tool.read_text().replace(
            "shutil.copyfile(source, out/'lib'/source.name)",
            "if source.name != 'libc.so.6': shutil.copyfile(source, out/'lib'/source.name)"))
        result = subprocess.run(["bash", "dist/apps/package-apps.sh"], cwd=self.root,
                                env=self.env, text=True, capture_output=True, timeout=HANG_BOUND)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("signed runtime is missing libc.so.6", result.stderr)
        self.assertFalse(list((self.root / "dist/app-release/tapp").glob("*.tapp")))

    def test_missing_default_keyboard_library_fails_even_for_partial_selection(self):
        self.env["FIXTURE_ARCH"] = "x86_64"
        (self.root / "keyboard/libxkbcommon.so.0").unlink()
        result = subprocess.run(["bash", "dist/apps/package-apps.sh"], cwd=self.root,
                                env=self.env, text=True, capture_output=True, timeout=HANG_BOUND)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("default SDK keyboard library is missing", result.stderr)
        self.assertFalse(list((self.root / "dist/app-release/tapp").glob("*.tapp")))

    def test_partial_release_carries_its_verified_sdk_fonts(self):
        for arch in ('x86_64', 'aarch64'):
            with self.subTest(architecture=arch):
                self.env['FIXTURE_ARCH'] = arch
                self.command('bash', 'dist/apps/package-apps.sh')
                fonts = next((self.root / 'dist/app-release/runtime/tilo-runtime').glob('*/lib/fonts'))
                self.assertEqual((fonts / 'fixture.ttf').read_bytes(), b'product font payload')
                with tarfile.open(self.root / f'dist/app-release/tilo-apps-{arch}.tar.gz') as archive:
                    self.assertTrue(any(name.endswith('/lib/fonts/fixture.ttf') for name in archive.getnames()))

    def test_invalid_product_fonts_stop_before_signing_app_packages(self):
        self.env.update(FIXTURE_ARCH='aarch64', FIXTURE_INVALID_FONTS='1')
        result = subprocess.run(['bash', 'dist/apps/package-apps.sh'], cwd=self.root,
                                env=self.env, text=True, capture_output=True, timeout=HANG_BOUND)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('invalid product font catalog', result.stderr)
        self.assertFalse(list((self.root / 'dist/app-release/tapp').glob('*.tapp')))

    def test_dropped_product_fonts_stop_before_signing_app_packages(self):
        self.env['FIXTURE_ARCH'] = 'aarch64'
        tool = self.root / 'target/release/tilo-runtime-bundle'
        tool.write_text(tool.read_text().replace(
            "shutil.copytree(source, out/'lib'/source.name)", 'pass'))
        result = subprocess.run(['bash', 'dist/apps/package-apps.sh'], cwd=self.root,
                                env=self.env, text=True, capture_output=True, timeout=HANG_BOUND)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('signed SDK is missing its verified product font catalog', result.stderr)
        self.assertFalse(list((self.root / 'dist/app-release/tapp').glob('*.tapp')))


if __name__ == "__main__":
    unittest.main()
