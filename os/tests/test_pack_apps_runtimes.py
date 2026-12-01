"""An image ships the language runtimes its app set names, once.

An app may run a script on a runtime's interpreter (`[entrypoint] runtime =
"bun/1.4.5+bun"`, and Python the same way). The image bakes each named
runtime's bundle where the launcher mounts it (tools/apps/runtime_packages.sh,
os/Containerfile), as it bakes the tilolang runtime; os/scripts/pack-apps.sh
requires the bundle of every runtime the plan or an app names, and installs no
runtime package into the store, whose tree would be a second copy of the
bundle's files. Which runtimes ship is read from the plan the compile wrote and
the apps' own manifests, never a hand-kept list.
"""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]
SCRIPT = REPO / 'os/scripts/pack-apps.sh'
RUNTIME_ID = 'tilo-runtime/2026.07+native.' + '0' * 32
BUN = 'bun/1.4.5+bun'
PYTHON = 'python/3.13.18+python'


class Packer:
    """A pack-apps.sh packing over a fixture tree with a plan of runtimes."""

    def __init__(self, root: Path, runtimes: list[str], baked: list[str]):
        self.root = root
        self.repo = root / 'repo'
        self.bins = root / 'bin'
        self.store = root / 'store'
        self.scratch = root / 'scratch'
        self.runtimes = root / 'runtimes'
        self.log = root / 'install.log'
        for directory in (self.repo / 'apps', self.bins, self.store, self.scratch,
                          self.runtimes):
            directory.mkdir(parents=True, exist_ok=True)
        (self.store / 'registry.toml').write_text('[[entry]]\nid="existing"\n')
        for runtime in baked:
            bundle_dir = self.runtimes / runtime.split('/', 1)[1]
            bundle_dir.mkdir(parents=True)
            (bundle_dir / 'bundle.toml').write_text('signed\n')
        self.plan = root / 'app-plan.json'
        self.plan.write_text(json.dumps({
            'catalog': [], 'tilolang': [], 'runtimes': runtimes,
        }))
        bundle = root / 'bundle'
        bundle.write_text('''#!/bin/bash
set -eu
case "$1" in
 key) case "$2" in
       generate) printf synthetic-private-key > "$4" ;;
       pubkey) printf '%064d\\n' 1 ;;
       *) exit 18 ;;
      esac ;;
 verify) test -f "$2/bundle.toml" ;;
 *) exit 18 ;;
esac
''')
        verify = root / 'verify'
        verify.write_text('#!/bin/sh\nexit 0\n')
        # `app --offline-store STORE install TAPP ...`, the call recorded.
        install = root / 'install'
        install.write_text(f'''#!/bin/bash
set -eu
test "$1" = --offline-store && test "$3" = install || exit 28
store=$2
tapp=$4
printf '%s\\n' "$tapp" >> '{self.log}'
printf '[[entry]]\\nid="%s"\\n' "$(cat "$tapp")" >> "$store/registry.toml"
''')
        for tool in (bundle, verify, install):
            tool.chmod(0o755)
        self.bundle, self.verify, self.install = bundle, verify, install

    def pack(self, **overrides):
        environment = {
            'PATH': os.defpath, 'HOME': str(self.root), 'TMPDIR': str(self.scratch),
            'REPO': str(self.repo), 'STORE': str(self.store), 'BIN_DIR': str(self.bins),
            'APP_PLAN': str(self.plan),
            'BUNDLE_BIN': str(self.bundle), 'PKG_BIN': str(self.verify),
            'INSTALL_BIN': str(self.install), 'SHIM_BIN': '/missing',
            'RUNTIME_ROOT': str(self.runtimes), 'RUNTIME_ID': RUNTIME_ID,
            'REQUIRE_MIN': '0',
        }
        environment.update(overrides)
        child = subprocess.Popen(['bash', str(SCRIPT)], env=environment,
                                 stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        stdout, stderr = child.communicate()
        return subprocess.CompletedProcess(child.args, child.returncode, stdout, stderr)

    def installed(self) -> list[str]:
        """The packages `app install` was called with, by file name."""
        if not self.log.exists():
            return []
        return [Path(line).name for line in self.log.read_text().splitlines()]


class LanguageRuntimeTests(unittest.TestCase):
    def test_the_runtimes_the_plan_names_ship_as_their_bundles_alone(self):
        with tempfile.TemporaryDirectory() as directory:
            packer = Packer(Path(directory), [BUN, PYTHON], [BUN, PYTHON])
            result = packer.pack()
            self.assertEqual(result.returncode, 0, result.stderr)
            # No runtime package goes into the store: its tree would copy the bundle's files.
            self.assertEqual(packer.installed(), [])
            self.assertEqual((packer.store / 'registry.toml').read_text(),
                             '[[entry]]\nid="existing"\n')
            self.assertIn('ships runtime bun/1.4.5+bun', result.stderr)
            self.assertIn('ships runtime python/3.13.18+python', result.stderr)

    def test_a_plan_with_no_language_runtime_ships_none(self):
        with tempfile.TemporaryDirectory() as directory:
            packer = Packer(Path(directory), [], [BUN])
            result = packer.pack()
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertNotIn('ships runtime', result.stderr)

    def test_a_packaged_app_needs_the_runtime_its_own_manifest_names(self):
        # One rule for every app, planned or prebuilt: an app names bun in its own manifest, and
        # the packing requires bun's bundle, with no plan to read the set from.
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            tapps = root / 'tapps'
            tapps.mkdir()
            (tapps / 'discord.tapp').write_text('so.tilo.discord\n')
            inspect = root / 'inspect'
            inspect.write_text('''#!/bin/sh
[ "$1" = verify ] && exit 0
[ "$1" = inspect ] || exit 9
cat <<'MANIFEST'
id  = "so.tilo.discord"
identity  = "ed25519:0000000000000000000000000000000000000000000000000000000000000001"
--- manifest.toml ---

[package]
id = "so.tilo.discord"
kind = "app"
name = "Discord"
optional-runtimes = ["bun/1.4.5+bun"]

[entrypoint]
type = "cli"
runtime = "bun/1.4.5+bun"
bin = "bin/bun"

payload-size: 12 bytes
--- payload (1 files) ---
  main.js  (blake3:00, 12 bytes)
MANIFEST
''')
            inspect.chmod(0o755)
            for baked, ok in (([BUN], True), ([], False)):
                with self.subTest(baked=baked):
                    packer = Packer(root / ('with' if ok else 'without'), [], baked)
                    result = packer.pack(TAPP_DIR=str(tapps), PKG_BIN=str(inspect), APP_PLAN='')
                    if ok:
                        self.assertEqual(result.returncode, 0, result.stderr)
                        self.assertEqual(packer.installed(), ['discord.tapp'])
                        self.assertIn('ships runtime bun/1.4.5+bun', result.stderr)
                    else:
                        self.assertNotEqual(result.returncode, 0)
                        self.assertIn('no bun runtime baked', result.stderr)
                        self.assertEqual(packer.installed(), [])

    def test_a_runtime_the_image_did_not_bake_fails_the_packing(self):
        # The bundle bake and the packing read the same plan: a plan naming a
        # runtime the image did not bake is a failed image, not an app that boots
        # into "its runtime is missing".
        with tempfile.TemporaryDirectory() as directory:
            packer = Packer(Path(directory), [BUN], [])
            result = packer.pack()
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('no bun runtime baked', result.stderr)


if __name__ == '__main__':
    unittest.main()
