"""A session's runtime directory: what it clears, and what a device daemon answers in.

`dist/dev/session-runtime.sh` is what `dist/dev/nested-session.sh` asks before it empties the
directory it runs on, and before it removes it as it ends. A daemon that serves a named profile
— another computer of the person's, which a walk starts beside the session and hands the session
its link — keeps its native endpoint in that directory, and the session keeps it too; otherwise
the daemon is left answering on a socket nobody can reach it at.
"""
import socket
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
HELPER = ROOT / "dist/dev/session-runtime.sh"


def a_socket(path: Path) -> None:
    """Bind `path` as a Unix socket, as a daemon serving the runtime would."""
    held = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    held.bind(str(path))
    held.close()


def answers(runtime: Path) -> bool:
    """Whether the launcher finds a device daemon answering in `runtime`, as it asks it."""
    asked = subprocess.run(
        ["bash", "-c", '. "$1"; machine_daemon_answers_in "$2"', "bash", str(HELPER),
         str(runtime)],
        capture_output=True, text=True)
    assert asked.returncode in (0, 1), asked.stderr
    return asked.returncode == 0


class MachineDaemonAnswersIn(unittest.TestCase):
    def test_a_profile_daemons_socket_keeps_the_runtime(self):
        with tempfile.TemporaryDirectory() as directory:
            sockets = Path(directory) / "tilo" / "profile-0123456789abcdef"
            sockets.mkdir(parents=True)
            a_socket(sockets / "native.sock")
            self.assertTrue(answers(Path(directory)))

    def test_a_runtime_with_no_daemon_is_the_sessions_to_clear(self):
        with tempfile.TemporaryDirectory() as directory:
            (Path(directory) / "tilo" / "profile-0123456789abcdef").mkdir(parents=True)
            self.assertFalse(answers(Path(directory)))

    def test_a_sessions_own_daemon_leaves_the_runtime_to_the_session(self):
        # The daemon `dist/dev/device-daemon.sh` starts answers at `tilo/native.sock`, and it
        # starts after the session cleared the directory: a socket left there is a dead one, and
        # the session clears it with the rest.
        with tempfile.TemporaryDirectory() as directory:
            (Path(directory) / "tilo").mkdir()
            a_socket(Path(directory) / "tilo" / "native.sock")
            self.assertFalse(answers(Path(directory)))

    def test_a_file_where_the_socket_was_is_no_daemon(self):
        with tempfile.TemporaryDirectory() as directory:
            sockets = Path(directory) / "tilo" / "profile-0123456789abcdef"
            sockets.mkdir(parents=True)
            (sockets / "native.sock").touch()
            self.assertFalse(answers(Path(directory)))


if __name__ == "__main__":
    unittest.main()
