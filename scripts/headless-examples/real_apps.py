#!/usr/bin/env python3
"""A headless Tilo session with the tree's own apps, started the way the image starts them.

This is the one way a check gets a desktop where the real apps run: the session
`dist/dev/nested-session.sh` starts, with the tree's apps installed as signed
packages and launched through the session's own `tilo-launcher` and sandbox.
Nothing here starts an app binary directly, and nothing here touches the live
desktop: the session renders on lavapipe alone (`--software`), on a private
runtime directory and a throwaway identity.

The build (`dist/dev/nested-session-build.sh`) makes the session, its programs,
the apps and the runtime library they link; it is made once and every start
reuses it (`--no-build`). With TILO_NESTED_SESSION_BUILD_EXEC set, that build
runs whole through that command prefix (a tool that runs it in a builder's copy
of the worktree and brings `target/nested-session` back), so a machine without
the toolchain or the RAM for it still gets a session.

As a library, `Session` is the session and the tools that act in it:
`Session.start()`, `session.open("so.tilo.tasks")` to launch
an app through the desktop, `session.windows()`, `session.snapshot(path)`,
`session.click_named(...)`, `session.type(...)`. `tilolang-e2e.py` and
`canvas-e2e.py` build on it.

As a command:

  # start a session, open Tasks through the desktop, write its window to a PNG
  python3 scripts/headless-examples/real_apps.py --start --open tasks --shot /tmp/tasks.png

  # leave it running and drive it with tilo-control from anywhere
  python3 scripts/headless-examples/real_apps.py --start --keep --state /tmp/my-session

`--start` prints its ready JSON (control socket, runtime directory, state
directory, the session script's pid) once the desktop answers with a frame, so
a caller waits for that line instead of guessing. Stop a kept session with
`kill -TERM -<pid>`, which stops its apps, services and bus too.
"""

from __future__ import annotations

import argparse
import contextlib
import json
import os
import re
import select
import shlex
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
import uuid
from collections.abc import Callable
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
SESSION = REPO / "dist/dev/nested-session.sh"
# The apps every session installs unless it names its own: what a check of a
# desktop needs to see a person's work in it.
APPS = "files settings notes"
# Where cargo builds, as cargo reads it.
TARGET = Path(os.environ.get("CARGO_TARGET_DIR") or REPO / "target")
# Where the nested-session build lands (dist/dev/nested-session-build.sh).
BUILD = Path(os.environ.get("TILO_NESTED_SESSION_BUILD") or TARGET / "nested-session")
# The MCP revision the MCP server speaks.
MCP_PROTOCOL = "2025-06-18"


class Failed(Exception):
    """A step of the harness did not get what it waited for."""


class Refused(Failed):
    """The session refused a request: its own error code and message."""

    def __init__(self, op: str, err: dict):
        self.code = err.get("code", "unknown")
        self.message = err.get("message", "")
        super().__init__(f"{op} refused: {json.dumps(err)[:2000]}")


def control_socket_from_argv(argv: list[str] | None = None) -> Path:
    """The running session a script was pointed at: its first argument, else
    `$TILO_TEST_CONTROL`, else the default `tilo-control` uses too."""
    argv = sys.argv if argv is None else argv
    if len(argv) > 1:
        return Path(argv[1])
    explicit = os.environ.get("TILO_TEST_CONTROL")
    if explicit:
        return Path(explicit)
    runtime = os.environ.get("XDG_RUNTIME_DIR")
    if not runtime or not os.path.isabs(runtime):
        raise Failed("no control socket: pass one, or set TILO_TEST_CONTROL "
                     "(XDG_RUNTIME_DIR is unset, so there is no private default)")
    return Path(runtime) / "tilo-session/test-control.sock"


def app_id(name: str) -> str:
    """The application id of the tree's app `name` (its directory under apps/)."""
    if name == "files":
        name = "file-explorer"
    return f"so.tilo.{name}"


def launch_lines(log: str) -> list[dict]:
    """Every `tilo::launch_latency` line of a session log, with its fields: the session's own
    account of each open, from the ask (`requested`) through the launcher's start (`spawned`) and
    the window's mapping (`mapped`) to the frame showing it on screen (`presented`), each with
    its `stage`, its `epoch` and the fields it logged."""
    from datetime import datetime, timezone

    pattern = re.compile(
        r"^\S+Z\s+\w+\s+(?P<target>[A-Za-z0-9_:]+):\s*(?P<message>.*)$")
    fields = re.compile(r"(\w+)=(\S+)")
    lines = []
    for raw in log.splitlines():
        match = pattern.match(raw.strip())
        if not match or match.group("target") != "tilo::launch_latency":
            continue
        message = match.group("message")
        stage = None
        for name, word in (("requested", "application launch requested"),
                           ("spawned", "application launcher spawned"),
                           ("mapped", "application toplevel mapped"),
                           ("presented", "application first frame presented")):
            if message.startswith(word):
                stage = name
        if stage is None:
            continue
        line = dict(fields.findall(message))
        line["stage"] = stage
        line["message"] = message
        line["epoch"] = datetime.fromisoformat(
            raw.strip().split()[0].replace("Z", "+00:00")
        ).astimezone(timezone.utc).timestamp()
        lines.append(line)
    return lines


def run(argv, **kwargs) -> str:
    result = subprocess.run(argv, text=True, capture_output=True, **kwargs)
    if result.returncode != 0:
        raise Failed(
            f"{' '.join(map(str, argv))} failed ({result.returncode}): "
            f"{result.stderr.strip()[-2000:]}"
        )
    return result.stdout


class DeviceDaemon:
    """This computer's device daemon for a session a proof starts on a scratch state of its own:
    started as the person's own service starts one (`dist/dev/device-daemon.sh`), it founds the
    development person, keeps their workspaces, and starts the session beside it as their shell.
    A session is one of a computer's, and its identity is made through its daemon only, so a
    proof that runs a session with none has no person and no workspace."""

    def __init__(self, env: dict, log: Path, programs: Path | None = None) -> None:
        self.env = env
        self.log = Path(log)
        self.programs = Path(programs) if programs is not None else BUILD / "bin"
        self.pid: int | None = None

    def start(self) -> None:
        """Start the daemon in `env`, wait for it to answer, and found the person through it."""
        started = subprocess.run(
            ["bash", "-c",
             '. "$1" && start_device_daemon "$2" "$3" && printf "%s\\n" "$device_daemon_pid"',
             "_", str(REPO / "dist" / "dev" / "device-daemon.sh"),
             str(self.programs), str(self.log)],
            env=self.env, capture_output=True, text=True,
        )
        if started.returncode != 0:
            said = self.log.read_text(errors="replace")[-2000:] if self.log.exists() else ""
            raise Failed(f"the device daemon did not start: {started.stderr.strip()}\n{said}")
        self.pid = int(started.stdout.strip().splitlines()[-1])

    def said(self, tail: int = 80) -> str:
        """The end of what the daemon and the shell it started wrote."""
        if not self.log.exists():
            return "the device daemon wrote nothing"
        return "\n".join(self.log.read_text(errors="replace").splitlines()[-tail:])

    def stop(self) -> None:
        """Stop the daemon and the session shell it started: they lead one process group."""
        if self.pid is None:
            return
        try:
            os.killpg(self.pid, signal.SIGTERM)
        except ProcessLookupError:
            pass
        # A dir this proof is about to remove is not pulled from under a daemon still unmounting.
        end = time.time() + 5
        while time.time() < end:
            try:
                os.kill(self.pid, 0)
            except ProcessLookupError:
                break
            time.sleep(0.05)
        self.pid = None


def until(what: str, check, deadline: float = 60.0, step: float = 0.25):
    end = time.monotonic() + deadline
    while time.monotonic() < end:
        value = check()
        if value:
            return value
        time.sleep(step)
    raise Failed(f"timed out waiting for {what}")


def search_answer_shown(answer: dict, query: str, wanted=()) -> bool:
    """Whether a `search_rows` answer is the one a capture waits for: the query
    shown is the one typed, the palette is no longer filling in, and every name
    in `wanted` is listed.

    The palette publishes its rows a frame or two after the keys are typed, and
    a source that answers on a worker can join a moment after the palette stops
    saying it is filling in (`search_expecting`), so a capture taken on the keys
    alone shows "Searching…" or a row short of what the query finds."""
    if answer.get("query") != query or answer.get("searching"):
        return False
    titles = [row.get("title") or "" for row in answer.get("rows") or []]
    return all(any(name in title for title in titles) for name in wanted)


def publisher_identity(state: Path) -> Path:
    """The key the session script generated for `state`, which never leaves it: what signs the
    packages built for the state, and what its system store lists as the system's own app
    publisher (dist/dev/nested-session.sh)."""
    return state / "keys/publisher.json"


def app_publisher(state: Path) -> str:
    """The public half of `state`'s key, hex-encoded: what another state is told to list as its
    app publisher (`Session.start(app_publishers=...)`) when it is handed packages built here."""
    return (state / "keys/runtime-publishers.txt").read_text().split()[0]


def session_account():
    """The account the session runs as, or None when this caller is the session's
    own user already.

    A person's desktop runs as the person, and so does everything on it: a
    program that finds itself root is not on a seat (Chromium refuses to run
    unsandboxed as root, and the shell runtime is a user service). A caller that
    is root and starts a session beside its own work — a check in a VM of its own
    — names the ordinary account in `$TILO_SESSION_USER`, and the session, its
    apps and its services are started as that account; what the caller does
    around it stays the caller's."""
    name = os.environ.get("TILO_SESSION_USER")
    if not name or os.geteuid() != 0:
        return None
    import pwd

    try:
        return pwd.getpwnam(name)
    except KeyError:
        raise Failed(f"$TILO_SESSION_USER names {name!r}, and this machine has no "
                     "such account") from None


def hand_over(path: Path, account) -> None:
    """`path` and what is under it become the session account's, as a person's
    own files are: the session writes there, and the caller only reads what it
    made."""
    targets = [str(path)]
    for root, dirs, files in os.walk(path):
        targets += [os.path.join(root, name) for name in dirs + files]
    for target in targets:
        held = os.lstat(target)
        if (held.st_uid, held.st_gid) != (account.pw_uid, account.pw_gid):
            os.chown(target, account.pw_uid, account.pw_gid, follow_symlinks=False)


def as_account(account) -> list[str]:
    """The prefix that runs a program as the session account, with that
    account's groups and no others."""
    return ["setpriv", f"--reuid={account.pw_uid}", f"--regid={account.pw_gid}",
            "--init-groups", "--"]


def shader_cache(state: Path) -> Path:
    """Where lavapipe keeps the machine code it compiles a shader to, under the
    session's own cache: the test environment's shared cache belongs to the
    account that prepared the run, and a session started as the person cannot
    write there. A shader compiled the first time a process draws with it costs
    seconds, and losing the cache pays that on every window's first draw."""
    cache = state / "cache" / "shader-cache"
    cache.mkdir(parents=True, exist_ok=True)
    return cache


def account_env(account, state: Path) -> dict:
    """What a program started as the session account needs of its own: the
    account's home and scratch, its name, and the checkout and build it reads
    even though the caller's account owns them (git would call them another
    account's repository, and the session's provenance check reads the tree it
    built from)."""
    shaders = shader_cache(state)
    os.chown(shaders, account.pw_uid, account.pw_gid)
    env = {
        "HOME": account.pw_dir,
        "USER": account.pw_name,
        "LOGNAME": account.pw_name,
        # The session's own config, data, state and cache: the caller's are the
        # caller's account's, and a session that writes into them is refused.
        # Mesa's shader cache is the one that matters most: the render
        # service's warm-up compiles every pipeline on extra devices and the
        # frames that follow read what it compiled, which they cannot when the
        # cache its caller named is somebody else's.
        "XDG_CONFIG_HOME": str(state / "config"),
        "XDG_DATA_HOME": str(state / "data"),
        "XDG_STATE_HOME": str(state / "state"),
        "XDG_CACHE_HOME": str(state / "cache"),
        "MESA_SHADER_CACHE_DIR": str(state / "cache" / "mesa-shader-cache"),
        # The caller's temporary directory is the caller's alone; the session
        # scratch belongs to the account like the rest of its state.
        "TMPDIR": str(state / "tmp"),
        # The seat's runtime directory, when the caller made one: a login's
        # session has `/run/user/<uid>`, which the launcher and the compositor
        # both name. Without one the session makes its own under /tmp.
        "XDG_RUNTIME_DIR": os.environ.get("TILO_SESSION_RUNTIME", ""),
        "MESA_SHADER_CACHE_DIR": str(shaders),
    }
    # Behind any git settings the caller already gave its programs.
    count = int(os.environ.get("GIT_CONFIG_COUNT") or 0)
    env.update({f"GIT_CONFIG_KEY_{count}": "safe.directory",
                f"GIT_CONFIG_VALUE_{count}": "*",
                "GIT_CONFIG_COUNT": str(count + 1)})
    return env


def control_binary() -> Path:
    """`tilo-control` of the build the session runs from."""
    return BUILD / "bin/tilo-control"


def socket_length_refusal(path: Path | str) -> str:
    """Why `path` cannot be a control socket, or "" when it can: Linux holds a
    socket's path in 108 bytes including its terminating NUL."""
    size = len(os.fsencode(str(path)))
    if size > 107:
        return (f"control socket path is {size} bytes; Linux Unix sockets allow at "
                f"most 107. Choose a shorter path inside a private runtime directory.")
    return ""


def main_loop_wait(socket_path: Path | str) -> str:
    """Where the main loop of the session serving `socket_path` waits, as its liveness socket
    (`<socket>.live`, crates/platform/liveness) answers a heartbeat: the main thread's state and
    stack once the loop missed the heartbeat's budget, or "" when it answered or nothing listens."""
    try:
        with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
            s.settimeout(10)
            s.connect(f"{socket_path}.live")
            s.sendall(b'{"op":"heartbeat","budget_ms":2000}\n')
            buf = b""
            while b"\n" not in buf:
                chunk = s.recv(1 << 20)
                if not chunk:
                    break
                buf += chunk
        answer = json.loads(buf.partition(b"\n")[0] or b"null") or {}
    except (OSError, ValueError):
        return ""
    stalled = answer.get("stalled")
    if not stalled:
        return ""
    main = stalled.get("halfway") or next(iter(stalled.get("threads") or []), None) or {}
    frames = " | ".join(
        frame.strip() for frame in str(main.get("backtrace", "")).splitlines() if frame.strip())
    return (f"; its main loop missed a 2 s heartbeat, using "
            f"{stalled.get('main_thread_cpu_ms')} ms of CPU, state={main.get('state')} "
            f"wait={main.get('wait')}: {frames}")


def control_call(socket_path: Path | str, payload: dict | str, timeout: float = 30.0) -> dict:
    """One request on a session's test control socket and its reply.

    The reply's one key names its shape (`ok`, `state`, `answer`, ...); an `err`
    reply raises. `payload` is a dict or its JSON text. See
    crates/desktop/session/src/test_control.rs for the ops. `wait_ms` holds the
    reply until the invocation settles, and the socket timeout outlasts it."""
    if isinstance(payload, str):
        payload = json.loads(payload)
    wait = payload.get("wait_ms", 0) / 1000.0
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
        s.settimeout(timeout + wait)
        try:
            s.connect(str(socket_path))
            s.sendall(json.dumps(payload).encode() + b"\n")
            buf = b""
            while b"\n" not in buf:
                chunk = s.recv(1 << 20)
                if not chunk:
                    raise Failed(f"the control socket closed mid-reply to {payload.get('op')}")
                buf += chunk
        except TimeoutError as error:
            # A session that stopped answering is a failure a caller records, never a bare
            # timeout that ends the walk: it names the socket, how long it waited and where the
            # session's main loop waits, which its liveness socket answers on its own threads.
            raise Failed(
                f"the control socket {socket_path} did not answer {payload.get('op')} "
                f"in {timeout + wait:g} s ({error}){main_loop_wait(socket_path)}") from error
    reply = json.loads(buf.partition(b"\n")[0])
    if "error" in reply:
        raise Refused(payload.get("op"), reply["error"])
    return reply


# The action model's frame version, as `tilo_actions::remote::REMOTE_ACTIONS_VERSION` names it.
FRAME_VERSION = 5


def frame(message: dict) -> dict:
    """The action model's frame carrying `message`, as a session's control socket reads it."""
    return {"version": FRAME_VERSION, "message": message}


# What the listings asked of the session so far: whole listings read, the pages they took and how
# often a listing started over on a stale cursor. A step that waits on a row reads what it cost.
LISTED = {"listings": 0, "pages": 0, "restarts": 0, "first_pages_ms": 0, "later_pages_ms": 0}


def listing(ask, needle: str = "", app: str | None = None) -> tuple[list, str]:
    """Every row a session lists that mentions `needle` — only `app`'s where one is named — page
    by page: each a catalogue row (`provider`, `app_id`, `resource`, and the `action` with its
    `address`), and the revision the rows belong to. `ask` sends one frame and answers the frame
    that came back. Rows of one application are asked for as such: a provider builds the rows a
    caller names and not every row there is."""
    start = {"needle": needle, "max_results": 64}
    if app:
        start["app_id"] = app
    rows, query, revision = [], start, ""
    # What the listing did, for the failure that says it never ended: a listing restarted on
    # every stale cursor names how often, and how many revisions it saw, so a catalogue that
    # keeps changing under it is told from one that pages without end.
    restarts, revisions = 0, set()
    LISTED["listings"] += 1
    for _ in range(256):
        LISTED["pages"] += 1
        asked = time.monotonic()
        answer = ask(frame({"CatalogueRequest": {"correlation": 1, "query": query}}))
        # A first page builds the listing; a later one reads what it built.
        took = round((time.monotonic() - asked) * 1000)
        LISTED["first_pages_ms" if query is start else "later_pages_ms"] += took
        result = answer["message"]["CatalogueResponse"]["result"]
        if "Ok" not in result:
            raise Refused("listing", refusal(result.get("Err", result)))
        page = result["Ok"]
        revisions.add(page.get("revision"))
        revision = page.get("revision") or revision
        if page.get("stale_cursor"):
            restarts += 1
            LISTED["restarts"] += 1
            rows, query = [], start
            continue
        if page.get("budget_exhausted"):
            raise Failed(f"the listing for {needle!r} stopped at a work limit after {len(rows)} rows")
        rows += page.get("rows", [])
        if page.get("exhausted"):
            return rows, revision
        if not page.get("next_cursor"):
            raise Failed(f"the listing for {needle!r} ended with no cursor and not exhausted")
        query = {**start, "cursor": page["next_cursor"], "revision": page["revision"]}
    raise Failed(f"the listing for {needle!r} ran past 256 pages: restarted {restarts} times on "
                 f"a stale cursor, {len(revisions)} revisions seen, {len(rows)} rows since the "
                 f"last restart")


def catalogue(ask, needle: str = "", app: str | None = None) -> list:
    """Every row a session lists that mentions `needle`, or only `app`'s (see [`listing`])."""
    return listing(ask, needle, app)[0]


def live_listing(session, app, workspace):
    """Read an app's rows and its one live peer from the same workspace catalogue."""
    peer = None

    def page(request):
        nonlocal peer
        reply = session.control(request)
        response = reply["message"]["CatalogueResponse"]
        asked = request["message"]["CatalogueRequest"]
        if (set(reply) != {"message", "version"} or type(reply["version"]) is not int
                or reply["version"] != FRAME_VERSION
                or set(reply["message"]) != {"CatalogueResponse"}
                or set(response) != {"correlation", "result"}
                or type(response["correlation"]) is not int
                or response["correlation"] != asked["correlation"]
                or set(response["result"]) not in ({"Ok"}, {"Err"})):
            raise Failed("mismatched catalogue response")
        listing = response["result"].get("Ok")
        if listing is not None and not listing.get("stale_cursor"):
            if (not isinstance(listing["revision"], str) or not listing["revision"]
                    or ("cursor" in asked["query"] and asked["query"]["revision"] != listing["revision"])
                    or not isinstance(listing["rows"], list) or listing.get("unavailable")):
                raise Failed("invalid catalogue page or revision")
            live = [p.get("provider") for p in listing.get("providers", [])
                    if p.get("live") is True and p.get("workspace") == workspace
                    and p.get("app_id") == app]
            if (len(live) != 1 or not isinstance(live[0], str)
                    or not re.fullmatch("[0-9]+", live[0]) or peer not in (None, live[0])):
                raise Failed(f"expected one stable live provider of {app}")
            peer = live[0]
        return reply

    try:
        rows, _ = listing(page, app=app)
        return peer, rows
    except (KeyError, AttributeError, TypeError, ValueError) as error:
        raise Failed(f"invalid live listing for {app}") from error


def catalogue_revision(ask) -> str | None:
    """The revision the rows a session lists now belong to, asked without rows: a listing read
    before is the session's own while the revision holds, and is read again when it moved. `ask`
    sends one frame and answers the frame that came back; a page that names no revision answers
    `None`, and the caller reads the rows rather than trust a listing it cannot place."""
    answer = ask(frame({"CatalogueRequest": {"correlation": 1, "query": {"max_results": 0}}}))
    result = answer["message"]["CatalogueResponse"]["result"]
    if "Ok" not in result:
        raise Refused("listing", refusal(result.get("Err", result)))
    return result["Ok"].get("revision") or None


def record(ask, workspace: str, app: str, record_id: str, wait_ms: int | None = None,
           after: str | None = None) -> dict:
    """The record `record_id` of `app` in `workspace` as the session's record API reads it, held
    up to `wait_ms` while its revision is still `after`: its readings (`records`, `revision`).
    `ask` sends one frame and answers the frame that came back."""
    read = {"workspace": workspace, "app": app, "record": record_id}
    if wait_ms:
        read["wait_ms"] = wait_ms
    if after is not None:
        read["after"] = after
    answer = ask(frame({"ResourceRead": {"correlation": 1, "read": read}}))
    result = answer["message"]["ResourceReading"]["result"]
    if "Ok" not in result:
        raise Refused("read", refusal(result.get("Err", result)))
    return json.loads(result["Ok"])


class HeldRead:
    """A read of one record held on a connection of its own (`record`): answered once the
    record's revision is not `after`, or when `wait_ms` passed. A write that landed before the
    read was asked answers it at once, its revision being another already. `close` ends the
    connection whether or not it was answered."""

    def __init__(self, socket_path: Path | str, workspace: str, app: str, record_id: str,
                 after: str, wait_ms: int) -> None:
        self.read = (workspace, app, record_id)
        self.after, self.wait_ms = after, wait_ms
        self.line = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.line.settimeout(wait_ms / 1000 + 30)
        self.line.connect(str(socket_path))

    def answer(self) -> dict:
        return record(self.ask, *self.read, wait_ms=self.wait_ms, after=self.after)

    def ask(self, message: dict) -> dict:
        self.line.sendall(json.dumps(message).encode() + b"\n")
        buf = b""
        while b"\n" not in buf:
            chunk = self.line.recv(1 << 20)
            if not chunk:
                raise Failed(f"the control socket closed the held read of {self.read[1:]}")
            buf += chunk
        reply = json.loads(buf.partition(b"\n")[0])
        if "err" in reply:
            raise Refused("read", reply["err"])
        return reply

    def close(self) -> None:
        with contextlib.suppress(OSError):
            self.line.shutdown(socket.SHUT_RDWR)
        self.line.close()


def address(row: dict) -> tuple[str, str] | None:
    """The resource and action a catalogue row invokes, or None for a row of a resource alone."""
    found = (row.get("action") or {}).get("address")
    return (found["resource"], found["action"]) if found else None


def invocation(provider: str, resource: str, action: str, args: dict | None = None,
               wait_ms: int | None = None, confirmed: bool = False) -> dict:
    """The frame that invokes `resource`'s `action` of `provider` with `args`, its answer held
    up to `wait_ms` while it runs; `confirmed` when the person confirms it as it asks."""
    if not (isinstance(resource, str) and isinstance(action, str)) or "\x1f" in resource:
        raise TypeError(f"an invocation names its resource and its action apart, each as text: "
                        f"{resource!r}, {action!r}")
    request = {
        "invocation": str(uuid.uuid4()),
        "target": {"provider": provider, "address": {"resource": resource, "action": action}},
        "argument": {"Json": args} if args is not None else "None",
    }
    if wait_ms:
        request["wait_ms"] = wait_ms
    if confirmed:
        request["confirmation"] = "Confirmed"
    return frame({"Invoke": request})


def live_read(ask, provider: str, resource: str, action: str, args: dict | None = None,
              wait_ms: int = 10_000) -> dict:
    """The value `resource`'s `action` of `provider` reads now, for an action whose result stays
    current: its invocation starts the read, and the state it stands at carries the read's whole
    answer as its item — a followed read never settles, so an invocation that waited for one
    would be refused as having no result to end."""
    answer = ask(invocation(provider, resource, action, args))
    receipt = answer["message"]["Receipt"]
    status = receipt["status"]
    if isinstance(status, dict) and "Rejected" in status:
        raise Refused("invoke", refusal(status["Rejected"]["error"]))
    if isinstance(status, dict) and "Completed" in status:
        return status["Completed"]["output"]["value"]
    observed = ask(frame({"Observe": {
        "correlation": 1,
        "invocation": receipt["invocation"],
        "wait_ms": wait_ms,
    }}))
    state = observed["message"]["Update"]["state"]
    if state is None:
        raise Failed(f"{resource}'s {action} read stood nowhere: {json.dumps(observed)[:500]}")
    item = state["update"]
    if item.get("state") != "item":
        raise Failed(f"{resource}'s {action} read answered no value: {item}")
    return item["value"]


# The code each refusal of the action model goes by, as `ActionCallError::code` names it.
ERROR_CODES = {
    "Unavailable": "remote_actions_unavailable", "UnknownAction": "unknown_action",
    "NotPermitted": "not_permitted", "ConfirmationRequired": "action_confirmation_required",
    "InvalidRequest": "invalid_arguments", "StaleRevision": "stale_revision",
    "UnknownInvocation": "unknown_invocation", "InvocationConflict": "invocation_conflict",
    "NotCancellable": "not_cancellable", "Refused": "refused", "NotReady": "not_ready",
    "Unanswered": "unanswered",
}


def refusal(error) -> dict:
    """A refusal of the action model (`ActionCallError` as a frame carries it): its code and
    what it says."""
    variant = error if isinstance(error, str) else next(iter(error), "")
    return {"code": ERROR_CODES.get(variant, variant), "message": json.dumps(error)}


class Status(dict):
    """A receipt's status. The session's old answer kept it under `receipt`/`update`; reading
    those keys here is a leftover of that answer, so it fails saying so instead of finding
    nothing."""

    OLD_KEYS = ("receipt", "update")

    def _refuse(self, key):
        if key in self.OLD_KEYS:
            raise KeyError(f"{key!r} is the old receipt's shape; a status is one of "
                           f"`Accepted`, `{{Completed: ...}}`, `{{Failed: ...}}`: {dict(self)!r}")

    def __getitem__(self, key):
        self._refuse(key)
        return super().__getitem__(key)

    def get(self, key, default=None):
        self._refuse(key)
        return super().get(key, default)


def receipt(answer: dict) -> dict | str:
    """Where an invocation frame's answer says it stands (`"Accepted"`, `{"Completed": ...}`,
    `{"Failed": ...}`); a refusal raises, with its code and reason."""
    status = answer["message"]["Receipt"]["status"]
    if isinstance(status, dict) and "Rejected" in status:
        raise Refused("invoke", refusal(status["Rejected"]["error"]))
    return Status(status) if isinstance(status, dict) else status


def checked_output(session, request, what):
    """Only a successful reply to this exact invocation can establish an effect."""
    try:
        response = session.control(request)
        if (not isinstance(response, dict) or set(response) != {"version", "message"}
                or type(response["version"]) is not int
                or response["version"] != FRAME_VERSION):
            raise Failed(f"invalid {what.partition(' of ')[0]} frame")
        reply = response["message"]["Receipt"]
        if reply["invocation"] != request["message"]["Invoke"]["invocation"]:
            raise Failed(f"receipt for a different {what}")
        status = receipt(response)
    except (KeyError, TypeError, AttributeError, ValueError) as error:
        raise Failed(f"invalid receipt for {what}") from error
    done = status.get("Completed") if isinstance(status, dict) else None
    output = done.get("output") if isinstance(done, dict) else None
    if (set(response["message"]) != {"Receipt"} or set(reply) != {"invocation", "status"}
            or not isinstance(output, dict) or set(status) != {"Completed"} or set(done) != {"output"}
            or output.keys() - {"value", "resources"}
            or not isinstance(output.get("resources", []), list)
            or any(not isinstance(item, str) for item in output.get("resources", []))):
        kind = list(status) if isinstance(status, dict) else status
        raise Failed(f"{what} did not complete: {kind}")
    return output


def window_workspace(session, *windows, state=None):
    """Match windows to the held layout by tab, group and Foreign surface.

    window_rows renders the workspace name, which can change or be shared.
    state_dump serializes workspace.id and omits that name. A scoped or locked
    dump that omits the owning tab cannot establish the binding.
    """
    def identifier(value):
        if type(value) is not int or not 0 < value < 2**64:
            raise Failed("invalid window, group or tab identifier")
        return value

    def rows(parent, field):
        items = parent[field]
        if not isinstance(items, list):
            raise Failed(f"invalid workspace layout {field}")
        return items

    try:
        if state is None:
            state = session.state_dump()
        tree = state["workspace_tree"]
        active = tree["active"]
        if (state["chrome"]["session_locked"] is not False
                or not isinstance(active, str) or not active
                or sum(row["workspace"] == active for row in rows(state, "held_workspaces")) != 1):
            raise Failed("the active workspace is not available")
        workspaces = rows(tree, "workspaces")
        if sum(ws["id"] == active for ws in workspaces) != 1:
            raise Failed("expected one active workspace in the layout")
        tabs = [(ws["id"], strip, group, tab)
                for ws in workspaces for strip in rows(ws, "strips")
                for group in rows(strip, "window_groups") for tab in rows(group, "tabs")]
        for window in windows:
            tab_id = identifier(window["tab"])
            window_id = identifier(window["window"])
            matches = [(wid, strip, group, tab) for wid, strip, group, tab in tabs
                       if identifier(tab["id"]) == tab_id]
            if len(matches) != 1:
                raise Failed("expected one workspace owner of the window tab")
            wid, strip, group, tab = matches[0]
            tile = tab["tile"]
            if (wid != active or identifier(group["id"]) != identifier(window["group"])
                    or window["kind"] != "Foreign" or set(tile) != {"Foreign"}
                    or tile["Foreign"]["app_id"] != window["app_id"]
                    or identifier(tile["Foreign"]["surface_id"]) != window_id):
                raise Failed("the tab no longer holds this window in the active workspace")
            if type(window["active"]) is not bool:
                raise Failed("the window does not report its focus")
            if window["active"]:
                # The windows API computes focus even for a layout that has no
                # explicit strip/group pointer. Never infer focus from list order.
                strips, groups = tree["active_strip"], tree["active_group"]
                sid = identifier(strip["id"])
                if (identifier(group["active_tab"]) != tab_id
                        or not isinstance(strips, dict) or not isinstance(groups, dict)
                        or (active in strips and identifier(strips[active]) != sid)
                        or (str(sid) in groups and identifier(groups[str(sid)]) != group["id"])):
                    raise Failed("the focused tab changed during the workspace lookup")
        return active
    except (KeyError, TypeError, AttributeError) as error:
        raise Failed("missing or malformed window workspace binding") from error


def runtime_for(state: Path) -> Path:
    """The private runtime directory a session on `state` uses.

    `dist/dev/nested-session.sh` picks it (a login's XDG_RUNTIME_DIR, the
    user's /run/user seat, or a short directory of its own) and prints it, so no
    second copy of that rule can disagree with the launcher's."""
    printed = run([str(SESSION), "--print-runtime", "--state", str(state)])
    runtime = printed.strip()
    if not runtime:
        raise Failed("the session launcher named no runtime directory")
    return Path(runtime)


class ScriptedSession:
    """A headless session of the build a harness must drive, and nothing around it.

    `Session` starts the product session (`dist/dev/nested-session.sh`: the
    tree's apps installed as signed packages, launched through the desktop's
    own launcher). A harness whose subject is a build of its own — a release
    session a performance job compiled, an app's first frame, a control-socket
    demo — starts *that* binary instead, and finds it here: on a scratch profile
    under the caller's cache, with a private runtime directory from the one
    place that picks it, `TILO_TEST_CONTROL` pointing at its socket, and nothing
    of this login's session in its environment. `stop()` ends it and removes
    what it made.

    Without `profile`, the profile and runtime directory are removed on stop;
    with one, the caller keeps them (a second pass over the same profile)."""

    def __init__(self, binary: Path | str, *, profile: Path | str | None = None,
                 socket: Path | str | None = None, timeout: float = 60.0,
                 env: dict | None = None, log: Path | str | None = None):
        self.binary = Path(binary).resolve()
        self.extra_env = dict(env or {})
        self.log = Path(log) if log else None
        self._log_file = None
        self.kept = profile is not None
        if profile is None:
            cache = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache")
            cache.mkdir(parents=True, exist_ok=True)
            profile = Path(tempfile.mkdtemp(prefix="tilo-headless.", dir=cache))
        self.profile = Path(profile).resolve()
        for sub in ("config", "data", "state", "cache", "home", "identity",
                    "system/run", "system/fs-cache", "system/peer-cache"):
            (self.profile / sub).mkdir(parents=True, exist_ok=True, mode=0o700)
        self.profile.chmod(0o700)
        real_home = Path(os.path.realpath(os.environ.get("HOME") or "/"))
        if Path(os.path.realpath(self.profile / "home")) == real_home:
            raise Failed(f"profiling home {self.profile / 'home'} is this login's HOME")
        self.timeout = timeout
        self.runtime_dir = runtime_for(self.profile / "state")
        self.control_socket = Path(socket) if socket else self.runtime_dir / "tilo-session/test-control.sock"
        refusal = socket_length_refusal(self.control_socket)
        if refusal:
            raise Failed(refusal)
        self.proc: subprocess.Popen | None = None

    def env(self) -> dict:
        """The environment the session runs in: this login's toolchain and no
        session of its own."""
        env = {**os.environ}
        for name in ("DISPLAY", "WAYLAND_DISPLAY", "XDG_CURRENT_DESKTOP"):
            env.pop(name, None)
        env.update(
            # This session runs beside a live desktop, so it owns no machine of the one it runs on:
            # its services reach none of that desktop's daemons, and never the host's VPN helper
            # (crates/platform/tilo-paths/src/machine.rs). Every process it starts inherits it.
            TILO_MACHINE="hosted",
            TILO_TEST_CONTROL=str(self.control_socket),
            HOME=str(self.profile / "home"),
            XDG_CONFIG_HOME=str(self.profile / "config"),
            XDG_DATA_HOME=str(self.profile / "data"),
            XDG_STATE_HOME=str(self.profile / "state"),
            XDG_CACHE_HOME=str(self.profile / "cache"),
            MESA_SHADER_CACHE_DIR=str(shader_cache(self.profile)),
            XDG_RUNTIME_DIR=str(self.runtime_dir),
            TILO_IDENTITY_ROOT=str(self.profile / "identity"),
            TILO_AUTHORITY_SOCKET_DIR=str(self.profile / "system/run"),
            TILO_FS_CONTENT_PEER_CACHE_DIR=str(self.profile / "system/peer-cache"),
            **self.extra_env,
        )
        return env

    def start(self) -> "ScriptedSession":
        if self.proc is not None:
            raise Failed("the session is running already")
        if not self.binary.exists():
            raise Failed(f"compositor not built at {self.binary} "
                         f"(cargo build -p tilo-session --bin tilo-session)")
        self.runtime_dir.mkdir(mode=0o700, parents=True, exist_ok=True)
        self.control_socket.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        if self.control_socket.exists():
            with socket.socket(socket.AF_UNIX) as probe:
                probe.settimeout(1.0)
                try:
                    probe.connect(str(self.control_socket))
                except OSError:
                    self.control_socket.unlink(missing_ok=True)
                else:
                    raise Failed(f"a live session answers on {self.control_socket}")
        if self.log is not None:
            self.log.parent.mkdir(parents=True, exist_ok=True)
            self._log_file = self.log.open("a", encoding="utf-8")
            print(f"==> starting {self.binary} headless (profile {self.profile})",
                  file=self._log_file, flush=True)
        else:
            print(f"==> starting {self.binary} headless (profile {self.profile})",
                  file=sys.stderr)
        self.proc = subprocess.Popen(
            [str(self.binary), "--backend", "headless", "--test-control", str(self.control_socket)],
            env=self.env(),
            stdout=self._log_file or subprocess.DEVNULL,
            stderr=self._log_file or subprocess.DEVNULL, start_new_session=True)
        try:
            until("the session's control socket", self.control_socket.exists, self.timeout, 0.2)
            until("the session to answer", self.answers, self.timeout, 0.2)
        except BaseException:
            self.stop()
            raise
        return self

    def control(self, payload: dict | str, timeout: float = 30.0) -> dict:
        """One request on this session's control socket and its reply
        (`control_call`), as `Session.control` is for the product session."""
        return control_call(self.control_socket, payload, timeout)

    def answers(self) -> bool:
        """Whether the session answers a request on its control socket yet."""
        if self.proc is None or self.proc.poll() is not None:
            return False
        try:
            control_call(self.control_socket, {"op": "list_targets"}, timeout=5.0)
        except (OSError, Failed):
            return False
        return True

    def stop(self) -> None:
        proc, self.proc = self.proc, None
        if proc is not None and proc.poll() is None:
            try:
                os.killpg(proc.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            try:
                proc.wait(30)
            except subprocess.TimeoutExpired:
                os.killpg(proc.pid, signal.SIGKILL)
                proc.wait(10)
        if self._log_file is not None:
            self._log_file.close()
            self._log_file = None
        self.control_socket.unlink(missing_ok=True)
        shutil.rmtree(self.runtime_dir, ignore_errors=True)
        if not self.kept:
            shutil.rmtree(self.profile, ignore_errors=True)

    def __enter__(self) -> "ScriptedSession":
        return self.start()

    def __exit__(self, *_error) -> None:
        self.stop()


def build(*, apps: str = APPS, remote: str | None = None) -> None:
    """Build the session, its programs and `apps` into BUILD.

    Through `remote`, the app list goes in the program's own environment: a
    remote exec forwards the builder's environment, not this one's."""
    command = [str(REPO / "dist/dev/nested-session-build.sh")]
    if remote:
        argv = [*shlex.split(remote), "env", f"TILO_NESTED_APPS={apps}", *command]
    else:
        argv = command
    env = {**os.environ, "TILO_NESTED_APPS": apps}
    print(f"==> building the session and its apps into {BUILD}", file=sys.stderr)
    result = subprocess.run(argv, cwd=REPO, env=env)
    if result.returncode != 0:
        raise Failed(f"the nested-session build failed ({result.returncode})")


def prepare(state: Path, *, apps: str = APPS, built: bool = False, remote=None,
            app_publishers: list[str] | None = None) -> None:
    """Install `apps` and their runtime into `state`, ready for a session. `app_publishers` are
    listed as the system's own app publishers beside the state's key, as `Session.start` lists
    them."""
    if built:
        build(apps=apps, remote=remote)
    if not (BUILD / "bin/tilo-session").is_file():
        raise Failed(
            f"no session build in {BUILD}: run with --build, or "
            "dist/dev/nested-session-build.sh (through a remote exec when this "
            "machine has no toolchain)"
        )
    argv = [str(SESSION), "--no-build", "--prepare-only", "--headless", "--apps", apps,
            "--state", str(state)]
    for key in app_publishers or []:
        argv += ["--app-publisher", key]
    run(argv, cwd=REPO)


def tl_packages(state: Path, out: Path, names: list[str], *, build: bool = False) -> list[Path]:
    """`tilolang build` each of `names` (directories under apps/tl) against the runtime installed
    in the state's device store: their signed packages, for `Session.start(tapps=...)`."""
    tool = REPO / "target/debug/tilolang"
    if build:
        print("==> building the tilolang tool", file=sys.stderr)
        run(["cargo", "build", "-p", "tilolang-cli", "--bin", "tilolang"], cwd=REPO)
    if not tool.is_file():
        raise Failed(f"no tilolang tool at {tool} (cargo build -p tilolang-cli --bin tilolang)")
    runtime = (state / "apps/runtimes/.version").read_text().strip()
    tapps = []
    for name in names:
        print(f"==> tilolang build {name}", file=sys.stderr)
        before = {path for path in out.glob("*.tapp")}
        run([str(tool), "build", "--locked", str(REPO / "apps/tl" / name),
             "--search", str(REPO / "apps/tl"),
             "--out", str(out), "--tilo-runtime", f"tilo-runtime/{runtime}",
             "--identity", str(publisher_identity(state))], cwd=REPO)
        # The package is named by the app it declares, not by the directory it is written in:
        # `apps/tl/pdf` makes `pdf-viewer.tapp` (the PDF Viewer). Take the one package the
        # build just wrote, whichever name that app gives it.
        tapp = out / f"{name}.tapp"
        if not tapp.is_file():
            made = sorted({path for path in out.glob("*.tapp")} - before)
            if len(made) != 1:
                raise Failed(
                    f"tilolang build made no {tapp} and no one package to take its place: "
                    f"{[path.name for path in made]}")
            tapp = made[0]
        tapps.append(tapp)
    return tapps


class Agent:
    """One MCP client at a session's MCP server, on its own connection: a
    program of the login asking to act as an agent, served once the person
    answers the sheet the MCP server puts up."""

    # The agent's own program: it connects to the MCP server and carries its lines both ways.
    # An agent is a program of its own on the person's computer, and the server judges the
    # program at the other end of the socket; the walk's own process can't stand in for it,
    # since a walk that gave up root but kept it to take back is hidden from the person's
    # programs by the kernel.
    PROGRAM = (
        "import os, select, socket, sys\n"
        "s = socket.socket(socket.AF_UNIX)\n"
        "s.connect(sys.argv[1])\n"
        "ends = {0: s.fileno(), s.fileno(): 1}\n"
        "while ends:\n"
        "    for fd in select.select(list(ends), [], [])[0]:\n"
        "        data = os.read(fd, 65536)\n"
        "        if not data:\n"
        "            sys.exit(0)\n"
        "        os.write(ends[fd], data)\n"
    )

    def __init__(self, path: Path, name: str) -> None:
        self.name = name
        self.program = subprocess.Popen(
            [sys.executable, "-I", "-c", self.PROGRAM, str(path)],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, bufsize=0,
        )
        self.input = self.program.stdin
        self.output = self.program.stdout
        self.timeout: float | None = 120.0
        self.next_id = 1
        self.served = None
        self.send("initialize", {
            "protocolVersion": MCP_PROTOCOL,
            "capabilities": {},
            "clientInfo": {"name": name, "version": "1"},
        })

    def send(self, method: str, params: dict) -> int:
        request = {"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params}
        self.next_id += 1
        self.input.write(json.dumps(request).encode() + b"\n")
        return request["id"]

    def notify(self, method: str) -> None:
        self.input.write(json.dumps({"jsonrpc": "2.0", "method": method}).encode() + b"\n")

    def line(self) -> bytes:
        """The server's next line, or b"" at the connection's end; TimeoutError past the wait."""
        held = getattr(self, "held", b"")
        until = None if self.timeout is None else time.monotonic() + self.timeout
        while b"\n" not in held:
            left = None if until is None else max(0.0, until - time.monotonic())
            if not select.select([self.output], [], [], left)[0]:
                self.held = held
                raise TimeoutError("the MCP server answered nothing")
            data = os.read(self.output.fileno(), 65536)
            if not data:
                self.held = b""
                return held
            held += data
        line, _, self.held = held.partition(b"\n")
        return line + b"\n"

    def reply(self):
        """The answer to the request in flight, or None at the connection's end."""
        while True:
            line = self.line()
            if not line:
                return None
            try:
                message = json.loads(line)
            except json.JSONDecodeError:
                continue
            if "id" in message:
                return message

    def hears(self, timeout: float = 0.0) -> bool:
        """Whether the MCP server has sent anything back on this connection yet."""
        if b"\n" in getattr(self, "held", b""):
            return True
        ready, _, _ = select.select([self.output], [], [], timeout)
        return bool(ready)

    def answered(self, timeout: float = 120.0) -> bool:
        """Whether the MCP server answered its `initialize`, waiting up to `timeout`."""
        if self.served is not None:
            return "error" not in self.served
        self.timeout = timeout
        self.served = self.reply()
        return self.served is not None and "error" not in self.served

    def call(self, tool: str, arguments: dict):
        """(text, failed) of one tool call, once the MCP server answers it.

        A connection the person stopped answers nothing: writing to it fails,
        which is the same answer as no reply at all."""
        try:
            self.send("tools/call", {"name": tool, "arguments": arguments})
            message = self.reply()
        except OSError:
            return "the connection is over", True
        if message is None:
            return "", True
        try:
            result = message["result"]
        except KeyError:
            return json.dumps(message), True
        try:
            text = result["content"][0]["text"]
        except (KeyError, IndexError, TypeError):
            text = ""
        return text, bool(result.get("isError"))

    def close(self) -> None:
        for end in (self.input, self.output):
            try:
                end.close()
            except OSError:
                pass
        self.program.terminate()
        self.program.wait(5)


class Session:
    """One headless session on a state directory, and the tools that act in it."""

    def __init__(self, state: Path, ready: dict | None = None):
        self.state = Path(state).resolve()
        self.proc: subprocess.Popen | None = None
        self.ready = ready
        self.tag = ""
        self.launcher_log: Path | None = None
        self._launch_out = self.state
        # The device's own store the session installs its apps and runtimes in: its state's,
        # unless the caller named another with `TILO_APPS_DATA_DIR`.
        self.store = self.state / "apps"
        # The bundle root it was started with, when it named one (`TILO_RUNTIME_BUNDLE_DIR`).
        self.runtime_root: Path | None = None
        # The account the session runs as, when it is not the caller's own.
        self.account = None
        # What the last `open` cost: the catalogue listing that found the app's row, and the
        # invocation that started it (`opened_took`).
        self.opened_took: dict[str, int] = {}
        # The session's own catalogue as last read: the revision it was read at and the rows.
        # What a step lists is read once and reused while that revision holds (`actions`).
        self.catalogue: tuple[str, list[dict]] | None = None

    # -- lifecycle --

    def start(self, *, apps: str = APPS, fresh: bool = True, out: Path | None = None,
              tag: str = "session", tapps: list[Path] | None = None,
              env: dict | None = None,
              session_args: list[str] | None = None,
              app_publishers: list[str] | None = None,
              abort: Callable[[], str | None] | None = None,
              prepare: Callable[[], tuple[dict, dict]] | None = None) -> "Session":
        """Start the session on its state. `fresh` forgets the saved desktop, so
        the session opens the way a first login does; without it the
        workspaces, windows and their layout come back as they were left.
        `session_args` go to `tilo-session` itself, after the script's `--`:
        the further displays of a multi-display shell (`--output`), or another
        backend's options. `abort` is asked while the session starts, and a
        reason it gives ends the wait at once with that reason, for a start
        whose failure the wait would outlast (a service the session was told
        to rely on). `app_publishers` are the public keys of the other states
        whose packages `tapps` holds, listed as the system's own app publishers
        beside this state's key. `prepare` runs once the session's state is the account's
        and before its process starts: what a login does at that point, such
        as sign the account in to the machine's daemon, answered as the
        environment it adds and the descriptors handed on (`name`: `fd`)."""
        if self.proc is not None:
            raise Failed("the session is running already")
        self._launch_out = Path(out).resolve() if out else self.state
        self.state.mkdir(parents=True, exist_ok=True)
        self.tag = tag
        # The session's state is the account's own: the builds a prepare step
        # made as the caller under it become the session's to read and rewrite.
        self.account = session_account()
        if self.account is not None:
            (self.state / "tmp").mkdir(exist_ok=True)
            (self.state / "cache").mkdir(exist_ok=True)
            hand_over(self.state, self.account)
        # What this session was started with: a restart brings the same session
        # back — its apps, the tapps it installed and the arguments it was given
        # — so a person who signs in again meets the desktop they had.
        self._started_with = {"apps": apps, "tapps": tapps, "env": env,
                              "session_args": session_args, "app_publishers": app_publishers,
                              "out": self._launch_out,
                              "abort": abort, "prepare": prepare}
        # The launcher has errexit enabled and writes its progress before
        # starting the desktop. A stale handle on a VM's shared output mount
        # can make one of those writes exit the launcher. Keep its open log
        # and ready handshake on the session's local filesystem.
        self.launcher_log = self.state / f"session-{tag}.log"
        ready = self.state / f"ready-{tag}.json"
        ready.unlink(missing_ok=True)
        argv = [str(SESSION), "--no-build", "--headless", "--software", "--apps", apps,
                "--state", str(self.state), "--ready", str(ready)]
        if fresh:
            argv.append("--fresh-desktop")
        for tapp in tapps or []:
            argv += ["--install-tapp", str(tapp)]
        for key in app_publishers or []:
            argv += ["--app-publisher", key]
        if session_args:
            # Last: everything after the script's `--` is the session's own.
            argv += ["--", *session_args]
        launch_env = {**os.environ,
                      "RUST_LOG": os.environ.get("RUST_LOG", "warn,tilo::launch_latency=info"),
                      **(env or {})}
        if launch_env.get("TILO_APPS_DATA_DIR"):
            self.store = Path(launch_env["TILO_APPS_DATA_DIR"])
        if launch_env.get("TILO_RUNTIME_BUNDLE_DIR"):
            self.runtime_root = Path(launch_env["TILO_RUNTIME_BUNDLE_DIR"])
        if self.account is not None:
            # The session and everything it starts are the person's: their
            # account, their home, and the tree their account reads.
            argv = [*as_account(self.account), *argv]
            launch_env.update(account_env(self.account, self.state))
        # What a login does once the state is the account's and before the session runs: the
        # environment it adds, and the descriptors it hands the session.
        fds: dict[str, int] = {}
        if prepare is not None:
            added, fds = prepare()
            launch_env.update(added)
        print(f"==> starting the headless session ({tag}, lavapipe only)", file=sys.stderr)
        # The session script picks its own private runtime directory (a login's
        # XDG_RUNTIME_DIR, or a short one of its own where a container's exec
        # leaves that unset): its sockets never sit under the state, whose depth
        # is this caller's.
        try:
            with self.launcher_log.open("w") as log:
                self.proc = subprocess.Popen(
                    argv, stdout=log, stderr=subprocess.STDOUT, start_new_session=True,
                    env=launch_env, pass_fds=tuple(fds.values()),
                )
            try:
                until("the session to start", lambda: self._starting(ready, abort), 300, 0.25)
            except Failed as error:
                # A deadline with nothing said is a failure nobody can read: the launcher's own
                # words, and every service log the session wrote, go into the error the caller
                # records, so the start that did not answer says where it stopped.
                raise Failed(f"{error}\n{self._said_starting()}") from None
            if self.proc.poll() is not None:
                code = self.proc.returncode
                self.proc = None
                raise Failed(f"the session ended ({code}); see "
                             f"{self._launch_out / self.launcher_log.name}")
            self.ready = json.loads(ready.read_text())
            # A listing read on the session that just ended says nothing of this one.
            self.catalogue = None
            # A viewer is looking: headless frames are rasterized, and a snapshot
            # then covers what the session painted instead of an empty texture.
            self.control({"op": "watch", "watching": True})
        finally:
            self._keep_launch_file(self.launcher_log)
        self._keep_launch_file(ready)
        return self

    def _said_starting(self, lines: int = 40) -> str:
        """The end of what the launcher and the session's services said while the start was
        waited on: the only account of a start that never answered."""
        logs = [self.launcher_log, *sorted((self.state / "logs").glob("*.log"))]
        said = []
        for log in logs:
            if log is None or not log.is_file():
                continue
            text = log.read_text(errors="replace").splitlines()[-lines:]
            if text:
                said.append(f"--- {log.name}:\n" + "\n".join(text))
        return "\n".join(said) or "the launcher and the session wrote nothing"

    def _starting(self, ready: Path, abort: Callable[[], str | None] | None) -> bool:
        """Whether the session has started, or ended: `abort`'s reason for the start failing
        ends the wait with the reason itself, rather than the deadline's timeout."""
        if abort is not None:
            why = abort()
            if why:
                raise Failed(why)
        return ready.is_file() or self.proc.poll() is not None

    def _keep_launch_file(self, path: Path) -> None:
        if self._launch_out == path.parent:
            return
        try:
            self._launch_out.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, self._launch_out / path.name)
        except OSError as error:
            print(f"could not copy {path} to {self._launch_out}: {error}", file=sys.stderr)

    def stop(self) -> None:
        """Stop the session and everything it started: the script led each of
        its children's process groups, and its own cleanup stops them."""
        proc, self.proc = self.proc, None
        if proc is None:
            return
        if proc.poll() is None:
            try:
                os.killpg(proc.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            try:
                proc.wait(60)
            except subprocess.TimeoutExpired:
                os.killpg(proc.pid, signal.SIGKILL)
                proc.wait(10)
        self.ready = None
        if self.launcher_log is not None:
            self._keep_launch_file(self.launcher_log)

    def restart(self) -> "Session":
        self.stop()
        return self.start(fresh=False, tag=f"{self.tag}-again",
                          **getattr(self, "_started_with", {}))

    def running(self) -> bool:
        return self.proc is not None and self.proc.poll() is None

    def __enter__(self) -> "Session":
        return self

    def __exit__(self, *_error) -> None:
        self.stop()

    # -- the tools that act in it --

    def env(self) -> dict:
        """The environment `tilo-control` and `app` act on this session in."""
        state = self.state
        env = dict(os.environ)
        env.update(
            HOME=str(state / "home"),
            XDG_CONFIG_HOME=str(state / "config"),
            XDG_DATA_HOME=str(state / "data"),
            XDG_STATE_HOME=str(state / "state"),
            XDG_CACHE_HOME=str(state / "cache"),
            TILO_IDENTITY_ROOT=str(state / "identity"),
            TILO_APPS_DATA_DIR=str(self.store),
            TILO_RUNTIME_BUNDLE_DIR=str(self.runtime_root or self.store / "runtimes"),
            TILO_LAUNCHER_TRUSTED_PUBLISHERS_FILE=str(state / "keys/runtime-publishers.txt"),
            TILO_TEST_CONTROL=self.control_socket(),
            XDG_RUNTIME_DIR=self.runtime_directory(),
        )
        env.pop("TILO_APPS_SYSTEM_DIR", None)
        return env

    @classmethod
    def attach(cls, control: Path | str, runtime: Path | str | None = None) -> "Session":
        """A session another tool started, driven on its control socket.

        `control` is that socket (from `--start --keep`'s ready JSON, the
        session's `session.json`, or `$TILO_TEST_CONTROL`); `runtime` is the
        private runtime directory it made, when the caller has it. Nothing is
        started and nothing is stopped: what a drive of it asks for, and what
        it reads back, are the running session's own."""
        state = Path(runtime) if runtime else Path(".")
        return cls(state, ready={"control": str(control),
                                 **({"runtime": str(runtime)} if runtime else {})})

    def control_socket(self) -> str:
        """The test control socket this session answers on, from its ready file."""
        if self.ready is None:
            raise Failed("the session is not running")
        return self.ready["control"]

    def runtime_directory(self) -> str:
        """The private runtime directory this session made, from its ready file."""
        if self.ready is None:
            raise Failed("the session is not running")
        runtime = self.ready.get("runtime")
        if not runtime:
            raise Failed("this session was attached without its runtime directory")
        return runtime

    def control(self, payload: dict | str, timeout: float = 30.0) -> dict:
        """One request on the test control socket and its reply (`control_call`)."""
        if self.ready is None:
            raise Failed("the session is not running")
        return control_call(self.control_socket(), payload, timeout)

    def control_cmd(self, *args: str) -> str:
        """`tilo-control` of the build this session runs from, in the session's environment."""
        return run([control_binary(), *args], env=self.env())

    def control_json(self, *args: str):
        return json.loads(self.control_cmd(*args))

    def launch_read(self, request):
        """The exact catalogue or invocation reading used before a launch answer."""
        reply = self.control(request)
        try:
            kind, = request["message"]
            response = "CatalogueResponse" if kind == "CatalogueRequest" else "ResourceReading"
            body = reply["message"][response]
            if (set(reply) != {"version", "message"} or type(reply["version"]) is not int
                    or reply["version"] != FRAME_VERSION or set(reply["message"]) != {response}
                    or set(body) != {"correlation", "result"} or type(body["correlation"]) is not int
                    or body["correlation"] != request["message"][kind]["correlation"]
                    or set(body["result"]) not in ({"Ok"}, {"Err"})):
                raise Failed(f"mismatched {response} before a launch answer")
            if kind == "CatalogueRequest" and body["result"].get("Ok", {}).get("unavailable"):
                raise Failed("unavailable catalogue before a launch answer")
        except (KeyError, TypeError, ValueError, AttributeError) as error:
            raise Failed("invalid launch reading") from error
        return reply

    def actions(self, query: str = "", app: str | None = None, *, check_launch=False) -> list:
        """The rows the desktop lists for `query` (see `catalogue`), those listed for agents
        alone included ("Show this window"), which a person's palette leaves out; only `app`'s
        where one is named, which a provider builds without every other application's rows. A
        listing that moved on under the walk is walked again from its start.

        The session's own listing is read once and reused: a later read asks the catalogue's
        revision without its rows, and answers the rows it already has while that revision
        holds. A step's time is then the app's, not a catalogue read per lookup."""
        if app is not None or query:
            for _ in range(10):
                try:
                    return catalogue(self.launch_read if check_launch else self.control, query, app)
                except Refused as error:
                    if error.code != "stale_revision":
                        raise
            raise Failed(f"the actions for {query!r} kept moving on")
        if self.catalogue is None:
            self.catalogue = self.read_catalogue()
            return self.catalogue[1]
        try:
            revision = catalogue_revision(self.control)
        except Refused:
            revision = None
        if revision is not None and revision == self.catalogue[0]:
            return self.catalogue[1]
        self.catalogue = self.read_catalogue()
        return self.catalogue[1]

    def read_catalogue(self) -> tuple[str, list[dict]]:
        """The session's own catalogue, read again: the revision the rows belong to, and every
        row it lists now."""
        for _ in range(10):
            try:
                rows, revision = listing(self.control)
                return revision, rows
            except Refused as error:
                if error.code != "stale_revision":
                    raise
        raise Failed("the actions kept moving on")

    def search_rows(self) -> dict:
        """The open search's query, the rows it shows and whether it is still
        filling in, as of the last frame the shell drew (`search_rows`)."""
        return self.control({"op": "search_rows"})["answer"]

    def wait_search_rows(self, query: str, wanted=(), deadline: float = 30.0) -> dict:
        """The search's rows once they are the answer to `query`: the palette is
        no longer filling in and every row whose title holds a name in `wanted`
        is listed (see [`search_answer_shown`]). Shoot what a person sees only
        after this answers."""
        def shown():
            answer = self.search_rows()
            return answer if search_answer_shown(answer, query, wanted) else None

        return until(
            f"the search for {query!r} to show {list(wanted) or 'its rows'}",
            shown,
            deadline,
            step=0.01,
        )

    def record(self, workspace: str, app: str, record_id: str) -> dict:
        """The record `record_id` of `app` in `workspace` as it reads now (`record`)."""
        return record(self.control, workspace, app, record_id)

    def hold_record(self, workspace: str, app: str, record_id: str, after: str,
                    wait_ms: int) -> HeldRead:
        """A read of that record held until its revision is not `after` (`HeldRead`)."""
        return HeldRead(self.control_socket(), workspace, app, record_id, after, wait_ms)

    def invoke(self, provider: str, resource: str, action: str,
               args: dict | None = None) -> dict | str:
        """Invoke `resource`'s `action` of `provider` and answer where it stands once it
        settled, or after the ten seconds a session holds an answer (see `receipt`)."""
        return receipt(self.control(invocation(provider, resource, action, args, 10000)))

    def invoke_row(self, row: dict, args: dict | None = None) -> dict | str:
        """Invoke what the catalogue row `row` offers (see `invoke`). A refusal names the
        provider that refused: two may list the same resource and action."""
        try:
            return self.invoke(row["provider"], *address(row), args)
        except Refused as refused:
            raise Refused(f"invoke of {row['provider']}",
                          {"code": refused.code, "message": refused.message}) from None

    def open(self, app: str, deadline: float = 120.0, *, before_open=None) -> dict | str:
        """Open the installed app `app` (its application id) as the workspace offers it. What the
        ask cost is kept in `opened_took`, in milliseconds: the catalogue listing that found the
        app's `open` row (`listing_ms`), and the invocation that started it (`invoke_ms`).

        The row is asked for among that application's rows alone: a provider builds one app's
        rows for it rather than the whole catalogue's. When giving consent, `before_open`
        checks the unique offer and records which questions predate the invocation."""
        began = time.monotonic()
        resource = f"app.{app}"

        def offered():
            if before_open is None:
                return next((r for r in self.actions(app=app) if address(r) == (resource, "open")), None)
            rows = [r for r in self.actions(app=app, check_launch=True) if address(r) == (resource, "open")]
            if len(rows) > 1:
                raise Failed(f"ambiguous open of {app}")
            return rows[0] if rows else None

        row = until(f"the session to offer {app}", offered, deadline)
        listed = time.monotonic()
        if before_open is not None:
            # A walk about to give consent must check the offer before invoking it
            # and the reply against this very request before looking for the sheet.
            request = invocation(row["provider"], resource, "open", wait_ms=10000)
            before_open(row, request["message"]["Invoke"]["invocation"])
            output = checked_output(self, request, f"open of {app}")
            # record_launch returns no value on a desktop that forwards
            # the launch, or the publishing peer when it owns the ticket.
            value = output.get("value")
            if output and (set(output) != {"value"} or not isinstance(value, dict)
                           or set(value) != {"peer_id"} or type(value["peer_id"]) is not int
                           or value["peer_id"] < 0):
                raise Failed(f"unexpected output for open of {app}")
            receipt = Status(Completed={"output": output})
        else:
            receipt = self.invoke_row(row)
        self.opened_took = {"listing_ms": round((listed - began) * 1000),
                            "invoke_ms": round((time.monotonic() - listed) * 1000)}
        return receipt

    def windows(self, app: str | None = None) -> list:
        """The windows the shell holds: every one, or only `app`'s, which is what a wait for
        one app's window reads — the rows of every other window are not built for it."""
        request = {"op": "windows"}
        if app is not None:
            request["app_id"] = app
        return self.control(request)["answer"]["windows"]

    def presented_frames(self) -> int:
        """How many frames the session has presented, asked without window rows: the frame
        signal a walk of the shell waits on for the theme it switched to be drawn."""
        return self.control({"op": "windows", "rows": False})["answer"]["frames"]

    def state_dump(self) -> dict:
        return self.control({"op": "state_dump"})["state"]

    def launch(self, app: str, deadline: float = 120.0) -> dict:
        """Open `app` (its directory under apps/, or its application id) through
        the desktop's own launcher, and answer its window once it is up.

        An app the desktop already shows is answered by that window. The
        desktop offers an app's open only while it has no window, so waiting
        for that listing entry would wait on one that never comes; asking it to
        open an app it already shows is not wanted either. An app this device
        does not have is refused by the invoke, naming why. The answer says how
        long the ask took (`asked_ms`: the action listed, then invoked, each
        apart as `listing_ms` and `invoke_ms`) and how
        long the window took after it (`window_ms`), for a walk's record of an
        open."""
        ident = app if "." in app else app_id(app)
        began = time.monotonic()
        found = next((w for w in self.windows(ident) if w.get("app_id") == ident), None)
        if found is None:
            self.open(ident, deadline)
            asked = time.monotonic()
            found = until(f"the window of {ident}", lambda: next(
                (w for w in self.windows(ident) if w.get("app_id") == ident), None), deadline)
            return {**found, **self.opened_took, "title": found.get("title"),
                    "asked_ms": round((asked - began) * 1000),
                    "window_ms": round((time.monotonic() - asked) * 1000)}
        return {**found, "title": found.get("title"),
                "shown_ms": round((time.monotonic() - began) * 1000)}

    def processes(self, app: str) -> list:
        """The command lines of the running processes of `app`.

        The session's launcher starts an app from the store it installed it
        into, `/var/tilo-apps/<application id>/`: inside the sandbox that is the
        only place the app's own binary sits, so its processes say which app is
        up, not which one was asked for."""
        ident = app if "." in app else app_id(app)
        needle = f"/var/tilo-apps/{ident}/"
        found = []
        for entry in Path("/proc").iterdir():
            if not entry.name.isdigit():
                continue
            try:
                command = (entry / "cmdline").read_bytes()
            except OSError:
                continue
            line = command.replace(b"\0", b" ").decode(errors="replace")
            if needle in line:
                found.append(line.strip())
        return found

    def answering(self, app: str, deadline: float = 60.0) -> bool:
        """Whether `app` is up: the shell holds its window, and a process the
        compositor attributes to the app has drawn into it.

        Both are the system's, not a guess: the window is the one the shell
        placed for the app, and its frames are the commits of the client the
        compositor bound to that app (the app's own process, or the window
        process bound to a tilolang app), never the shell's card for a window
        still to come. What it draws is proved by what comes next: a control of
        its own pressed, and what that changes."""
        ident = app if "." in app else app_id(app)

        def up() -> bool:
            return any(w.get("app_id") == ident and (w.get("frames") or 0) > 0
                       for w in self.windows(ident))

        return until(f"{ident} to run with its window on the shell", up, deadline)

    def wait_target(self, name: str, deadline: float = 60.0) -> dict:
        """The control `name` once the surface showing it offers it."""
        return until(f"the control {name!r}", lambda: next(
            (t for t in self.targets(names=(name,)) if t["name"] == name), None), deadline)

    def click_at(self, x: float, y: float) -> dict:
        return self.control({"op": "click_at", "x": x, "y": y})

    def right_click_at(self, x: float, y: float) -> None:
        self.control({"op": "pointer_move", "x": x, "y": y})
        self.control({"op": "pointer_button", "pressed": True, "button": "right"})
        self.control({"op": "pointer_button", "pressed": False, "button": "right"})

    def click_doing(self, identity: str, verb: str = "activate") -> dict:
        """Press the control that does `identity` (an app action's, as `tilolang-e2e`'s `doing`
        writes it): wherever the window's composition draws it, in whatever language."""
        return self.control({"op": "click_named", "identity": identity, "verb": verb})

    def click_named(self, name: str, verb: str = "activate") -> dict:
        """Press the control `name`; `verb` is `activate` or `show-context-menu`."""
        return self.control({"op": "click_named", "name": name, "verb": verb})

    def click_named_within(self, name: str, within, verb: str = "activate") -> dict:
        """Press the control `name` that stands in the window whose rect `within` is `(x, y, w,
        h)`: a name more than one window goes by (each window's Show sidebar) is pressed on the
        one the step names, as a person's click lands in the window they are looking at."""
        return self.control({
            "op": "click_named", "name": name, "verb": verb,
            "within": [float(v) for v in within],
        })

    def targets(self, names=(), identities=(), prefixes=(), doing: str | None = None) -> list:
        """The controls the session shows now, narrowed to those `names`, `identities` or
        `prefixes` name, and to identities doing `doing`; none of them lists every control.
        A step asks for the controls it names, not the whole surface twice."""
        request: dict = {"op": "list_targets"}
        if names:
            request["names"] = list(names)
        if identities:
            request["identities"] = list(identities)
        if prefixes:
            request["prefixes"] = list(prefixes)
        if doing is not None:
            request["doing"] = doing
        return self.control(request)["targets"]

    def type(self, text: str) -> dict:
        return self.control({"op": "type", "text": text})

    def key(self, key: str) -> dict:
        return self.control({"op": "key", "key": key})

    def chord(self, modifier: str, key: str) -> None:
        """`modifier` held while `key` is typed, as Ctrl+N is."""
        self.control({"op": "key_down", "key": modifier})
        try:
            self.key(key)
        finally:
            self.control({"op": "key_up", "key": modifier})

    def own(self, path: Path) -> Path:
        """`path`, written for the session to read and change: the session
        account's, as its state is, when the session runs as an account."""
        if self.account is not None:
            os.chown(path, self.account.pw_uid, self.account.pw_gid)
        return path

    def snapshot(self, path: Path) -> Path:
        path = Path(path).resolve()
        path.parent.mkdir(parents=True, exist_ok=True)
        if self.account is not None:
            # The session writes the image, so the directory it writes into is
            # the session account's, as its state is.
            os.chown(path.parent, self.account.pw_uid, self.account.pw_gid)
        self.control({"op": "snapshot", "path": str(path)})
        until(f"the snapshot {path.name}",
              lambda: path.is_file() and path.stat().st_size > 0, 30, 0.1)
        return path

    def log(self) -> str:
        return (self.state / "logs/session.log").read_text(errors="replace")


def main() -> int:
    parser = argparse.ArgumentParser(
        description="A headless Tilo session with the tree's apps, started as the image starts them.",
        formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--start", action="store_true", help="start a session")
    parser.add_argument(
        "--state", type=Path,
        default=Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "tilo-real-apps",
        help="state directory (default: $XDG_CACHE_HOME/tilo-real-apps)")
    parser.add_argument("--out", type=Path, help="where logs, the ready JSON and --shot go")
    parser.add_argument("--apps", default=APPS, help=f"apps to install (default: {APPS!r})")
    parser.add_argument("--open", action="append", default=[], metavar="APP",
                        help="open an app through the desktop once the session is up (repeatable)")
    parser.add_argument("--shot", type=Path, help="snapshot the desktop to this PNG")
    parser.add_argument("--fresh", action=argparse.BooleanOptionalAction, default=True,
                        help="forget the saved desktop, as a first login does (default: yes)")
    parser.add_argument("--keep", action="store_true", help="leave the session running")
    parser.add_argument("--build", action="store_true", help="build the session and its apps")
    parser.add_argument("--remote-exec", default=os.environ.get("TILO_NESTED_SESSION_BUILD_EXEC"),
                        help="run the build through this command prefix (default: "
                             "$TILO_NESTED_SESSION_BUILD_EXEC)")
    options = parser.parse_args()
    if not options.start and not options.shot and not options.open:
        parser.error("nothing to do: pass --start (and --open or --shot to show something)")

    out = options.out or options.state
    try:
        prepare(options.state, apps=options.apps, built=options.build, remote=options.remote_exec)
        session = Session(options.state)
        session.start(apps=options.apps, fresh=options.fresh, out=out)
        for app in options.open:
            window = session.launch(app)
            session.answering(app)
            print(json.dumps({"opened": app, "window": window.get("title")}), file=sys.stderr)
        if options.shot:
            session.snapshot(options.shot)
            print(json.dumps({"shot": str(options.shot)}), file=sys.stderr)
    except Failed as error:
        print(f"FAIL: {error}", file=sys.stderr)
        return 1
    print(json.dumps({**session.ready, "state": str(session.state),
                      "pid": session.proc.pid if session.proc else 0}))
    if not options.keep:
        session.stop()
        return 0
    # Kept: the caller owns the session now, and stops its process group.
    try:
        if session.proc is not None:
            session.proc.wait()
    except KeyboardInterrupt:
        pass
    finally:
        session.stop()
    return 0


if __name__ == "__main__":
    sys.exit(main())
