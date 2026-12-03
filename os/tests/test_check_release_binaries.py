"""The image's daemon and session are proved release builds where they are laid in.

A development daemon lists its own device key beside the system's app publishers,
and the system Settings' grant in a development state rests on a release image
never shipping one. Each binary carries the developer-override state it was
built with as the token it prints in `--version`, and the composition step reads
it from the bytes it lays in. A binary carrying `TILO_TEST_PLATFORM`, the
throwaway identity's test platform override, is refused too.
"""
from pathlib import Path
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[2]
SCRIPT = REPO / 'os/scripts/check-release-binaries.sh'


class ReleaseBinariesTests(unittest.TestCase):
    def exercise(self, runtime='dev-overrides=false', session=None, missing=None,
                 runtime_dir=True, dev_seat='daemon-dev-seat=false', test_platform=None):
        if session is None:
            session = runtime
        with tempfile.TemporaryDirectory() as directory:
            compiled = Path(directory) / 'compiled'
            compiled.mkdir()
            for name, token in (('tilo-runtime', runtime), ('tilo-session', session)):
                if name == missing:
                    continue
                # The tokens are data in the binary, as the compiler embeds the strings
                # `version_line` and the daemon's `--version` print.
                text = f' 0.1.0 {token}'
                if name == 'tilo-runtime' and dev_seat is not None:
                    text += f' {dev_seat}'
                if name == test_platform:
                    text += ' TILO_TEST_PLATFORM'
                binary = compiled / name
                binary.write_bytes(b'\x7fELF\x02\x01\x01\x00' + b'\x00' * 32
                                   + (text + '\n').encode())
            command = ['bash', str(SCRIPT), str(compiled) if runtime_dir else 'compiled']
            return subprocess.run(command, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                  text=True)

    def test_release_binaries_pass(self):
        result = self.exercise()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('honour no developer environment overrides', result.stderr)

    def test_a_daemon_that_honours_overrides_fails(self):
        result = self.exercise(runtime='dev-overrides=true')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('honours developer environment overrides', result.stderr)
        self.assertIn('tilo-runtime', result.stderr)

    def test_a_session_that_honours_overrides_fails(self):
        result = self.exercise(session='dev-overrides=true')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('honours developer environment overrides', result.stderr)
        self.assertIn('tilo-session', result.stderr)

    def test_a_binary_carrying_the_test_platform_override_fails(self):
        result = self.exercise(test_platform='tilo-session')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('honours the test platform override', result.stderr)
        self.assertIn('tilo-session', result.stderr)

    def test_a_daemon_with_the_dev_mode_fails(self):
        result = self.exercise(dev_seat='daemon-dev-seat=true')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('has the daemon dev mode', result.stderr)
        self.assertIn('tilo-runtime', result.stderr)

    def test_a_daemon_that_does_not_report_its_dev_mode_fails(self):
        result = self.exercise(dev_seat=None)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('does not report its daemon dev mode state', result.stderr)

    def test_a_binary_that_does_not_report_its_state_fails(self):
        result = self.exercise(runtime='built-somehow')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('does not report its developer environment override state', result.stderr)

    def test_a_missing_binary_fails(self):
        result = self.exercise(missing='tilo-session')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('is missing', result.stderr)

    def test_the_tree_must_be_named_absolutely(self):
        result = self.exercise(runtime_dir=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('absolute path', result.stderr)


if __name__ == '__main__':
    unittest.main()
