#!/usr/bin/env python3
"""The session's lock, end to end, in a headless session of its own.

One shell locks, refuses a password that is not the person's, and comes back
when the person's own is typed — every step read off the session itself, never
from the thing that asked for it:

  lock    the shell's own lock action locks the session, and the lock screen the
          session starts for it puts its own frame on the displays
  wrong   a password that is not the person's is checked and refused: the
          screen stays locked and keeps covering the shell
  unlock  the person's own password lifts it: the shell is back, and the screen
          that covered it is gone

The password check is a stand-in: a container has neither the installed
helper's PAM stack nor a login to check, so the session is given one with the
development-only `TILO_UNLOCK_HELPER` boundary, which answers as the installed
helper does (0 for the person's password, 1 for another). It writes every
password it was handed to a file, so the proof reads what the session actually
asked it, not what the screen said it asked.

Usage:
  ./session-lock-proof.py
"""
import json
import os
import pathlib
import shutil
import socket
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from real_apps import DeviceDaemon, address, catalogue, invocation, receipt  # noqa: E402

REPO = pathlib.Path(__file__).resolve().parents[2]
# The one place that picks a session's private runtime directory.
SESSION = REPO / "dist" / "dev" / "nested-session.sh"
# tools/ci/session-proofs.sh points this at the session build the run made.
SHELL = pathlib.Path(os.environ.get("TILO_SHELL_BINARY", REPO / "target" / "debug" / "tilo-session"))
# The build's programs, beside the session: its device daemon among them.
PROGRAMS = SHELL.parent
# The workspace a session shows when this computer has no person's workspace to show.
NO_WORKSPACE = "00000000-0000-0000-0000-000000000000"
PASSWORD = "correct horse battery staple"
WRONG = "not the person's password"

failures: list[str] = []


def check(label: str, ok: bool, detail: str = "") -> bool:
    print(f"  {'PASS' if ok else 'FAIL'}  {label}" + (f" — {detail}" if detail else ""))
    if not ok:
        failures.append(label)
    return ok


def runtime_directory(state: pathlib.Path) -> pathlib.Path:
    """The private runtime directory a session on `state` uses.

    The launcher picks it (a login's XDG_RUNTIME_DIR, the user's /run/user
    seat, or a short directory of its own) and prints it, so no second copy of
    that rule lives here."""
    printed = subprocess.run(
        [str(SESSION), "--print-runtime", "--state", str(state)],
        capture_output=True, text=True, check=True,
    )
    runtime = printed.stdout.strip()
    if not runtime:
        raise SystemExit("the session launcher named no runtime directory")
    return pathlib.Path(runtime)


class Shell:
    """A headless session on a scratch home of its own, driven at its socket."""

    def __init__(self) -> None:
        self.dir = pathlib.Path(tempfile.mkdtemp(prefix="tilo-lock-proof-"))
        self.home = self.dir / "home"
        self.identity = self.dir / "identity"
        for path in (self.home, self.identity):
            path.mkdir(parents=True, exist_ok=True)
        self.identity.chmod(0o700)
        # The shell's state is this scratch directory, as a launcher's state is
        # a session's: the runtime directory it answers in comes from there.
        self.runtime = runtime_directory(self.dir)
        self.runtime.mkdir(parents=True, mode=0o700, exist_ok=True)
        self.socket = self.runtime / "test-control.sock"
        self.attempts = self.dir / "attempts"
        self.helper = self.dir / "unlock-helper"
        self.helper.write_text(
            "#!/bin/sh\n"
            "# The installed helper's answers, with every password kept for the proof.\n"
            'read -r given || true\n'
            f'printf "%s\\n" "$given" >> "{self.attempts}"\n'
            f'[ "$given" = "{PASSWORD}" ] && exit 0\n'
            "exit 1\n"
        )
        self.helper.chmod(0o755)
        self.env = {
            **os.environ,
            "HOME": str(self.home),
            "TILO_TEST_CONTROL": str(self.socket),
            "TILO_UNLOCK_HELPER": str(self.helper),
            # The identity this shell opens with is this scratch directory's,
            # never the machine's: the shared tree is refused a throwaway.
            "TILO_IDENTITY_ROOT": str(self.identity),
            "XDG_RUNTIME_DIR": str(self.runtime),
            "XDG_DATA_HOME": str(self.dir / "data"),
            "XDG_CACHE_HOME": str(self.dir / "cache"),
            "XDG_STATE_HOME": str(self.dir / "state"),
            "XDG_CONFIG_HOME": str(self.dir / "config"),
        }
        self.env.pop("DISPLAY", None)
        self.env.pop("WAYLAND_DISPLAY", None)
        # This computer's daemon: a session is one of a computer's, and it makes the account's
        # identity through that daemon and starts the session as its shell.
        self.daemon = DeviceDaemon(self.env, self.dir / "device-daemon.log", PROGRAMS)
        self.session = None

    def start(self) -> None:
        """Start the session and wait until it answers on its socket."""
        if self.daemon.pid is None:
            self.daemon.start()
        self.socket.unlink(missing_ok=True)
        self.session = subprocess.Popen(
            [str(SHELL), "--backend", "headless", "--test-control", str(self.socket)],
            env=self.env,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            text=True,
        )
        end = time.time() + 60
        while time.time() < end:
            if self.socket.exists():
                return
            if self.session.poll() is not None:
                raise SystemExit(f"the session exited at startup: {self.session.stderr.read()}\n"
                                 f"{self.daemon.said()}")
            time.sleep(0.2)
        raise SystemExit(f"the session never answered on its socket\n{self.daemon.said()}")

    def stop(self) -> None:
        if self.session is None:
            return
        self.session.terminate()
        try:
            self.session.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.session.kill()
            self.session.wait()
        self.session = None

    def close(self) -> None:
        """Stop the session and the daemon whose shell it was."""
        self.stop()
        self.daemon.stop()

    def call(self, request: dict, timeout: float = 120.0) -> dict:
        """One request, one answer: the socket speaks a line of JSON each way."""
        with socket.socket(socket.AF_UNIX) as client:
            client.settimeout(timeout)
            client.connect(str(self.socket))
            client.sendall(json.dumps(request).encode() + b"\n")
            answer = b""
            while not answer.endswith(b"\n"):
                chunk = client.recv(1 << 20)
                if not chunk:
                    break
                answer += chunk
        return json.loads(answer)

    def chrome(self) -> dict:
        return (self.call({"op": "state_dump"}).get("state") or {}).get("chrome") or {}

    def workspaces(self) -> list:
        """The workspaces the shell shows, as its state names them."""
        state = self.call({"op": "state_dump"}).get("state") or {}
        return (state.get("workspace_tree") or {}).get("workspaces") or []

    def locked(self) -> bool:
        return self.chrome().get("session_locked") is True

    def screen_drawn(self) -> bool:
        """Whether the lock screen's own frame is what the displays show."""
        return self.chrome().get("lock_screen_drawn") is True

    def asked(self) -> list:
        """Every password the session handed its helper, in order."""
        if not self.attempts.exists():
            return []
        return self.attempts.read_text().splitlines()

    def lock_action(self) -> dict | None:
        """The session's own lock action, as the shell publishes it."""
        return next((row for row in catalogue(self.call, "lock")
                     if address(row) == ("session:screen", "lock")), None)


def until(check, timeout: float = 30.0):
    """The first value `check()` answers that is not falsy, within `timeout`; else None."""
    end = time.time() + timeout
    while time.time() < end:
        value = check()
        if value:
            return value
        time.sleep(0.2)
    return None


def main() -> int:
    if not SHELL.exists():
        print(f"FAIL: no session binary at {SHELL}", file=sys.stderr)
        return 1

    shell = Shell()
    try:
        # A development shell opens on the workspace this computer's daemon made for its person,
        # with the throwaway identity a development session runs under.
        print("\n[0] a shell of its own")
        shell.start()
        check("a development shell opens on its workspace",
              until(lambda: any(w.get("id") not in (None, "", NO_WORKSPACE)
                                for w in shell.workspaces()), 60),
              json.dumps(shell.workspaces())[:120])
        check("the shell answers, with no lock on it", not shell.locked())
        check("and no lock screen covers it", not shell.screen_drawn())

        print("\n[1] the shell locks itself, and its lock screen stands over it")
        lock = until(shell.lock_action)
        check("the shell publishes its own lock action", lock is not None)
        if lock is not None:
            receipt(shell.call(invocation(lock["provider"], *address(lock))))
        check("the session is locked", until(shell.locked))
        # What a person sees: not the shell's last frame, but the lock screen's
        # own, on every display. Read off the compositor, which only says so
        # once the lock client attached and committed a buffer.
        check("the lock screen's own frame is on the displays", until(shell.screen_drawn))

        print("\n[2] another password is refused, and the screen stays shut")
        shell.call({"op": "type", "text": WRONG})
        shell.call({"op": "key", "key": "Enter"})
        check("the session asks the helper", until(lambda: len(shell.asked()) >= 1),
              f"{len(shell.asked())} attempt(s)")
        check("the helper was handed what was typed", shell.asked()[:1] == [WRONG],
              ", ".join(shell.asked())[:80])
        check("the session stays locked", shell.locked())
        check("and the lock screen still covers the shell", shell.screen_drawn())

        print("\n[3] the person's own password brings the shell back")
        shell.call({"op": "type", "text": PASSWORD})
        shell.call({"op": "key", "key": "Enter"})
        check("the session unlocks", until(lambda: not shell.locked()))
        check("with the password that was typed", shell.asked()[1:2] == [PASSWORD],
              ", ".join(shell.asked())[:80])
        check("the lock screen is gone", until(lambda: not shell.screen_drawn()))
        state = shell.call({"op": "state_dump"}).get("state") or {}
        workspaces = (state.get("workspace_tree") or {}).get("workspaces") or []
        check("the shell behind it is readable again", bool(workspaces),
              ", ".join(str(workspace.get("name", "")) for workspace in workspaces))
    finally:
        shell.close()
        shutil.rmtree(shell.runtime, ignore_errors=True)
        shutil.rmtree(shell.dir, ignore_errors=True)

    print()
    if failures:
        print(f"FAILED: {len(failures)} check(s): {', '.join(failures)}")
        return 1
    print("The lock holds a person out and lets them back in. Every claim read off the session.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
