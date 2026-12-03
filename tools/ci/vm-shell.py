#!/usr/bin/env python3
"""A shell on a pty at a socket, for t's attach agent to relay to a person.

    vm-shell.py unix:/path/to/socket
    vm-shell.py tcp:127.0.0.1:PORT

Each connection gets a shell of its own on a pty of its own, as `/bin/bash -i`, and its bytes are
copied to and from the socket until either side ends. It runs inside the check's micro-VM as the
check's user, so the shell it serves is that user's; nothing listens outside the guest.
"""
import os
import pty
import select
import socket
import sys

CHUNK = 64 * 1024
SHELL = os.environ.get("VM_SHELL", "/bin/bash")


def say(msg):
    try:
        with open("/dev/hvc0", "w") as console:
            console.write(f"vm-shell: {msg}\n")
    except OSError:
        print(f"vm-shell: {msg}", file=sys.stderr, flush=True)


def serve(conn, addr):
    """One connection: a shell on a pty, its output to `conn` and `conn`'s bytes to it."""
    say("a connection")
    pid, fd = pty.fork()
    if pid == 0:
        try:
            os.execvp(SHELL, [SHELL, "-i"])
        finally:
            os._exit(127)
    try:
        while True:
            readable, _, _ = select.select([conn, fd], [], [])
            if fd in readable:
                try:
                    data = os.read(fd, CHUNK)
                except OSError:
                    data = b""
                if not data:
                    break
                conn.sendall(data)
            if conn in readable:
                data = conn.recv(CHUNK)
                if not data:
                    break
                os.write(fd, data)
    except OSError:
        pass
    finally:
        try:
            os.close(fd)
        except OSError:
            pass
        conn.close()
        say("a connection ended")
        try:
            os.kill(pid, 9)
        except OSError:
            pass
        os.waitpid(pid, 0)


def main(argv):
    if len(argv) != 2:
        sys.exit("usage: vm-shell.py unix:PATH | tcp:HOST:PORT")
    kind, _, where = argv[1].partition(":")
    if kind == "unix":
        listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        try:
            os.unlink(where)
        except FileNotFoundError:
            pass
        old = os.umask(0o077)
        listener.bind(where)
        os.umask(old)
    elif kind == "tcp":
        host, _, port = where.rpartition(":")
        listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        listener.bind((host, int(port)))
    else:
        sys.exit(f"vm-shell: {argv[1]} is neither unix:PATH nor tcp:HOST:PORT (one port, never a range)")
    listener.listen(8)
    say(f"listening on {argv[1]}")
    while True:
        conn, addr = listener.accept()
        pid = os.fork()
        if pid == 0:
            listener.close()
            serve(conn, addr)
            os._exit(0)
        conn.close()
        os.waitpid(-1, os.WNOHANG)


if __name__ == "__main__":
    main(sys.argv)
