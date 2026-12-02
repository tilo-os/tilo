"""What `--reset-identity` discards: the old person's trees, and nothing else.

The last class runs the real entry point, so the reset stops if that call goes.
"""
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
HELPER = ROOT / "dist/dev/session-reset.sh"
SESSION = ROOT / "dist/dev/nested-session.sh"

# A caller that happens to run inside another session, or for the machine, must not decide these.
CLEARED = ("TILO_IDENTITY_ROOT", "TILO_SESSION_MACHINE_DAEMON", "TILO_SESSION_MACHINE_FILES")

# A stand-in for the device daemon: its place lock held and pid written, and non-dumpable.
HOLDER = """import ctypes, fcntl, os, sys, time
fd = os.open(sys.argv[1], os.O_RDWR)
fcntl.flock(fd, fcntl.LOCK_EX)
os.ftruncate(fd, 0); os.write(fd, str(os.getpid()).encode())
ctypes.CDLL('libc.so.6').prctl(4, 0, 0, 0, 0)
print('locked', flush=True)
time.sleep(60)
"""


def environment(extra: dict | None = None) -> dict:
    env = {key: value for key, value in os.environ.items() if key not in CLEARED}
    return {**env, **(extra or {})}


def make(path: Path, text: str = "x") -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    return path


def sentinel(state: Path, rel: str = "state/tilo/device/own/workspace-a.workspace") -> Path:
    return make(state / rel)


def discard(state: str, mountinfo: str | None = None,
           env: dict | None = None) -> subprocess.CompletedProcess:
    """Run `discard_person_in state [mountinfo]` as `nested-session.sh` sources it."""
    call = ['. "$1"; shift; discard_person_in "$@"', "bash", str(HELPER), state]
    if mountinfo is not None:
        call.append(mountinfo)
    return subprocess.run(["bash", "-c", *call], capture_output=True, text=True,
                          env=environment(env))


def session(state: Path, *args: str, env: dict | None = None) -> subprocess.CompletedProcess:
    """Run `dist/dev/nested-session.sh` on `state`, as a caller does."""
    return subprocess.run(
        ["bash", str(SESSION), "--headless", "--state", str(state), *args],
        capture_output=True, text=True, env=environment(env))


def holding(lock: Path, state: Path) -> subprocess.Popen:
    """Start the stand-in daemon on `lock` and wait until it holds it."""
    held = subprocess.Popen(
        [sys.executable, "-c", HOLDER, str(lock)], stdout=subprocess.PIPE, text=True,
        env={**os.environ, "TILO_IDENTITY_ROOT": str(state / "identity")})
    assert held.stdout.readline().strip() == "locked"
    return held


def person(state: Path) -> list[Path]:
    """The trees a reset removes, as the tests lay them out."""
    return [
        state / "config/tilo/identity/accounts/1000/root.bin",
        state / "config/tilo/accounts/accounts.json",
        state / "identity/device/certs/device.bin",
        state / "secrets/channel.key",
        state / "home/.local/state/tilo/runtime/profile/runtime.lock",
        state / "config/tilo/state.json",
        state / "state/tilo/device/own/workspaces/workspace-a/workspace-a.workspace",
        state / "state/tilo/files/cache/trees/workspace-a/tree.automerge",
        state / "state/tilo/files/fs-capabilities.json",
        state / "state/tilo/cloud/accounts.json",
        state / "data/tilo-browser/cookies",
        state / "data/tilo-workspaces/workspace-a/so.tilo.notes/notes.db",
    ]


class ResetCase(unittest.TestCase):
    def refused(self, result: subprocess.CompletedProcess, words: str, kept: Path | None = None):
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn(words, result.stderr)
        if kept is not None:
            self.assertTrue(kept.exists(), kept)


class DiscardPersonIn(ResetCase):
    def test_the_old_persons_trees_go_and_the_sessions_own_stay(self):
        with tempfile.TemporaryDirectory() as directory:
            state = Path(directory)
            for path in person(state):
                make(path)
            kept = [state / "apps/runtimes/version/bundle.toml",
                    state / "system/pkgs/app/manifest.toml", state / "logs/session.log",
                    state / "fonts/Inter.ttf", state / "stamps/notes",
                    state / "state/tilo/cache-gc.json",
                    state / "data/tilo/language-packs/en/app.ftl",
                    state / "config/tilo/community.toml"]
            for path in kept:
                make(path)
            result = discard(str(state))
            self.assertEqual(result.returncode, 0, result.stderr)
            for path in person(state) + kept:
                self.assertEqual(path.exists(), path in kept, path)

    def test_a_symlink_as_the_last_component_is_removed_as_a_link(self):
        with tempfile.TemporaryDirectory() as directory:
            state = Path(directory)
            kept = make(state / "apps/keep/kept.txt")
            (state / "identity").symlink_to(state / "apps/keep")
            self.assertEqual(discard(str(state)).returncode, 0)
            self.assertFalse((state / "identity").is_symlink())
            self.assertTrue(kept.exists())

    def test_a_refusal_leaves_the_state_untouched(self):
        with tempfile.TemporaryDirectory() as directory:
            state = Path(directory) / "state dir"
            state.mkdir()
            earlier = sentinel(state, "config/tilo/identity/accounts/1000/root.bin")
            outside = Path(directory) / "outside"
            kept = make(outside / "kept.txt")
            (state / "data").symlink_to(outside)
            self.refused(discard(str(state)), "refusing to remove", earlier)
            self.assertTrue(kept.exists())

    def test_a_live_process_of_the_state_refuses_the_reset(self):
        with tempfile.TemporaryDirectory() as directory:
            state = Path(directory)
            kept = sentinel(state)
            held = subprocess.Popen(
                [sys.executable, "-c", "import time; time.sleep(60)"],
                env={**os.environ, "TILO_IDENTITY_ROOT": str(state / "identity")})
            try:
                self.refused(discard(str(state)), "a process of this state is still running", kept)
            finally:
                held.terminate()
                held.wait()

    def test_a_non_dumpable_daemon_holding_the_place_lock_refuses_the_reset(self):
        with tempfile.TemporaryDirectory() as directory:
            state = Path(directory)
            kept = sentinel(state)
            lock = make(state / "state/tilo/device/holder.lock")
            held = holding(lock, state)
            try:
                result = discard(str(state))
            finally:
                held.terminate()
                held.wait()
            self.refused(result, f"daemon still holds {lock} (pid {held.pid})", kept)

    def test_a_mount_below_a_tree_refuses_the_reset(self):
        paths = (("space", "state dir"), ("tab", "state\ttab"),
                 ("digit", "state 1"), ("backslash digit", "state\\1"))
        for name, state_name in paths:
            with self.subTest(name), tempfile.TemporaryDirectory() as directory:
                state = Path(directory) / state_name
                kept = sentinel(state, "state/tilo/files/fs-capabilities.json")
                mountinfo = Path(directory) / "mountinfo"
                mounted = (str(state / "state/tilo/files/mount")
                           .replace("\\", "\\134").replace(" ", "\\040")
                           .replace("\t", "\\011").replace("\n", "\\012"))
                mountinfo.write_text(f"36 25 0:32 / {mounted} rw,nosuid,nodev - fuse tilo rw\n")
                self.refused(discard(str(state), str(mountinfo)), "is mounted", kept)

    def test_a_link_where_the_lock_goes_refuses_the_reset(self):
        with tempfile.TemporaryDirectory() as directory:
            state = Path(directory)
            kept = sentinel(state, "state/tilo/files/fs-capabilities.json")
            outside = Path(directory) / "outside"
            outside.mkdir()
            (state / "state/tilo/device").symlink_to(outside)
            result = discard(str(state))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("is a link", result.stderr)
            self.assertTrue(kept.exists())
            self.assertEqual(list(outside.iterdir()), [])

    def test_a_lock_that_could_not_be_checked_refuses(self):
        with tempfile.TemporaryDirectory() as directory:
            state = Path(directory)
            kept = sentinel(state)
            tools = Path(directory) / "bin"
            tools.mkdir()
            make(tools / "flock", "#!/bin/sh\nexit 2\n").chmod(0o755)
            self.refused(discard(str(state), env={"PATH": f"{tools}:{os.environ['PATH']}"}),
                         "could not check", kept)

    def test_a_check_that_cannot_run_refuses(self):
        with tempfile.TemporaryDirectory() as directory:
            state = Path(directory)
            kept = sentinel(state, "identity/device/certs/device.bin")
            tools = Path(directory) / "bin"
            tools.mkdir()
            make(tools / "grep", "#!/bin/sh\nexit 3\n").chmod(0o755)
            with self.subTest("mountinfo"):
                self.refused(discard(str(state), str(state / "absent")), "cannot read", kept)
            with self.subTest("scan"):
                self.refused(discard(str(state), env={"PATH": f"{tools}:{os.environ['PATH']}"}),
                             "could not scan processes", kept)


class ResetThroughTheSession(ResetCase):
    """The real entry point: an app name nothing carries stops it right after the reset."""

    def test_the_session_calls_the_reset_on_reset_identity(self):
        with tempfile.TemporaryDirectory() as directory:
            state = Path(directory) / "state"
            for path in person(state):
                make(path)
            self.refused(session(state, "--reset-identity", "--apps", "no-such-app"),
                         "no app named no-such-app")
            for path in person(state):
                self.assertFalse(path.exists(), path)

    def test_prepare_only_leaves_the_person_alone(self):
        with tempfile.TemporaryDirectory() as directory:
            state = Path(directory) / "state"
            kept = sentinel(state)
            self.refused(
                session(state, "--prepare-only", "--reset-identity", "--apps", "no-such-app"),
                "no app named no-such-app", kept)

    def test_the_session_refuses_a_reset_while_it_is_running(self):
        with tempfile.TemporaryDirectory() as directory:
            state = Path(directory) / "state"
            kept = sentinel(state)
            (state / "session.pid").write_text(f"{os.getpid()}\n")
            self.refused(session(state, "--reset-identity", "--apps", "no-such-app"),
                         "already running", kept)

    def test_a_caller_whose_xdg_tree_is_the_sessions_own_passes(self):
        with tempfile.TemporaryDirectory() as directory:
            state = Path(directory) / "state"
            env = {key: str(state / tree) for key, tree in (
                ("HOME", "home"), ("XDG_CONFIG_HOME", "config"), ("XDG_DATA_HOME", "data"),
                ("XDG_STATE_HOME", "state"), ("XDG_CACHE_HOME", "cache"))}
            self.refused(session(state, "--apps", "no-such-app", env=env),
                         "no app named no-such-app")

    def test_refused_states(self):
        with tempfile.TemporaryDirectory() as directory:
            home = Path(directory) / "home"; home.mkdir()
            reset = ("--reset-identity", "--apps", "no-such-app")
            plain = ("--apps", "no-such-app")
            rows = [
                ("home", home, {"HOME": str(home)}, plain, "refusing state directory",
                 "fonts/kept"),
                ("data home", home / ".local/share", {"HOME": str(home)}, plain,
                 "refusing state directory", "fonts/kept"),
                ("trees", home / ".local/share/tilo", {"HOME": str(home)}, reset,
                 "the person's own", "identity/kept"),
                ("real home", home / "inner", {"HOME": str(home / "inner/home/alice")}, plain,
                 "refusing state directory", "fonts/kept"),
                ("machine", Path("/var/lib"), {}, reset, "machine's own person store", None),
                ("root", Path("/"), {}, reset, "refusing state directory /", None),
                ("daemon", home / "daemon", {"TILO_SESSION_MACHINE_DAEMON": "1"}, reset,
                 "the machine serves", None),
                ("files", home / "files", {"TILO_SESSION_MACHINE_FILES": "1"}, reset,
                 "the machine serves", None),
            ]
            for name, state, env, args, words, rel in rows:
                with self.subTest(name):
                    kept = sentinel(state, rel) if rel else None
                    self.refused(session(state, *args, env=env), words, kept)


if __name__ == "__main__":
    unittest.main()
