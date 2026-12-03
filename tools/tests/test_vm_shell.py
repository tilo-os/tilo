"""A shell on a pty at a socket, which t's attach agent relays to a held VM's session.

`tools/ci/vm-shell.py` serves each connection a shell of its own; a check's micro-VM runs it and
registers the socket as the VM's `console`, so `t vm console` is a shell in the box.
"""
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[2]
SHELL = ROOT / "tools/ci/vm-shell.py"


def until(what, ready, seconds=10.0):
    deadline = time.time() + seconds
    while time.time() < deadline:
        if ready():
            return
        time.sleep(0.05)
    raise AssertionError(f"{what} in {seconds} s")


class VmShellTests(unittest.TestCase):
    def serving(self, address):
        server = subprocess.Popen(
            [sys.executable, "-I", str(SHELL), address], stderr=subprocess.DEVNULL
        )
        self.addCleanup(server.wait, 10)
        self.addCleanup(server.terminate)
        return server

    def tell(self, conn):
        """What the shell says to `echo shell-$((20+3))`, read until its answer comes."""
        conn.settimeout(10)
        conn.sendall(b"echo shell-$((20+3))\r")
        seen = b""
        deadline = time.time() + 10
        while b"shell-23" not in seen and time.time() < deadline:
            seen += conn.recv(4096)
        return seen

    def test_a_unix_connection_gets_a_shell_that_answers(self):
        directory = tempfile.mkdtemp()
        path = os.path.join(directory, "console.sock")
        self.serving(f"unix:{path}")
        until("the socket", lambda: os.path.exists(path))
        conn = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        conn.connect(path)
        try:
            self.assertIn(b"shell-23", self.tell(conn))
        finally:
            conn.close()

    def test_a_tcp_connection_gets_one_too(self):
        probe = socket.socket()
        probe.bind(("127.0.0.1", 0))
        port = probe.getsockname()[1]
        probe.close()
        self.serving(f"tcp:127.0.0.1:{port}")
        conn = None
        deadline = time.time() + 10
        while conn is None and time.time() < deadline:
            try:
                conn = socket.create_connection(("127.0.0.1", port), timeout=1)
            except OSError:
                time.sleep(0.05)
        self.assertIsNotNone(conn)
        try:
            self.assertIn(b"shell-23", self.tell(conn))
        finally:
            conn.close()

    def test_a_bad_address_is_refused(self):
        result = subprocess.run(
            [sys.executable, "-I", str(SHELL), "pipe:nowhere"], capture_output=True, text=True, timeout=30
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("neither unix:PATH nor tcp:HOST:PORT", result.stderr)


if __name__ == "__main__":
    unittest.main()
