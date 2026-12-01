"""An image build refuses a daemon or session that honours developer overrides.

A development daemon lists its own device key beside the system's app publishers,
and the system Settings' grant in a development state rests on a release image
never shipping one. The release daemon and session report in `--version` the
state they were built with, and the packing that holds system-app-publishers to
the image signing key reads it back.
"""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[1] / 'scripts/pack-apps.sh'


class ReleaseBuildTests(unittest.TestCase):
    def exercise(self, report='dev-overrides=false', session_report=None, release_dir=True):
        if session_report is not None:
            reports = {'tilo-runtime': report, 'tilo-session': session_report}
        else:
            reports = {'tilo-runtime': report, 'tilo-session': report}
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            scratch, store, release = root / 'scratch', root / 'store', root / 'release'
            scratch.mkdir()
            store.mkdir()
            release.mkdir()
            (store / 'registry.toml').write_text('[[entry]]\nid="existing"\n')
            bundle = root / 'bundle'
            bundle.write_text('''#!/bin/bash
set -eu
case "$2" in
 generate) printf synthetic-private-key > "$4" ;;
 pubkey) printf '%064d\\n' 1 ;;
 *) exit 18 ;;
esac
''')
            bundle.chmod(0o755)
            for name in ('tilo-runtime', 'tilo-session'):
                binary = release / name
                binary.write_text(
                    f'#!/bin/sh\n[ "$1" = --version ] || exit 4\n'
                    f'echo "{name} 0.1.0 {reports[name]}"\n')
                binary.chmod(0o755)
            environment = {'PATH': os.defpath, 'HOME': str(root), 'TMPDIR': str(scratch),
                           'REPO': str(root), 'STORE': str(store), 'REQUIRE_MIN': '0',
                           'BUNDLE_BIN': str(bundle), 'PKG_BIN': '/bin/true',
                           'INSTALL_BIN': '/bin/true', 'SHIM_BIN': '/missing',
                           'RUNTIME_ID': 'tilo-runtime/2026.07+native.' + '0' * 32,
                           'TILO_IMAGE_BUILD': '1', 'SOURCE_DATE_EPOCH': '1790502039'}
            if release_dir:
                environment['RELEASE_BIN_DIR'] = str(release)
            result = subprocess.run(['bash', str(SCRIPT)], env=environment,
                                    stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
            self.assertEqual(list(scratch.iterdir()), [], 'ephemeral key directory survived')
            self.assertFalse(Path('/tmp/tilo-image-app-pack-stage').exists())
            return result

    def test_a_release_daemon_and_session_report_no_overrides(self):
        result = self.exercise()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_a_daemon_that_honours_overrides_fails_the_image(self):
        result = self.exercise(report='dev-overrides=true')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('honours developer environment overrides', result.stderr)
        self.assertIn('tilo-runtime', result.stderr)

    def test_a_session_that_honours_overrides_fails_the_image(self):
        result = self.exercise(session_report='dev-overrides=true')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('honours developer environment overrides', result.stderr)
        self.assertIn('tilo-session', result.stderr)

    def test_a_binary_that_does_not_report_its_state_fails_the_image(self):
        result = self.exercise(report='built-somehow')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('does not report its developer environment override state', result.stderr)

    def test_an_image_build_must_name_the_release_binaries(self):
        result = self.exercise(release_dir=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('requires RELEASE_BIN_DIR', result.stderr)


if __name__ == '__main__':
    unittest.main()
