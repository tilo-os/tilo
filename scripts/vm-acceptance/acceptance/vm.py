"""The suite's only way into the VM: the `tilo-vm` CLI.

Everything goes through `tilo-vm control` (the compositor's control socket:
semantic ops first), `tilo-vm input` (uinput devices on the account's own seat),
`tilo-vm shot` and `tilo-vm account exec` (what the account's session sees). Nothing
here uses raw ssh or copies files into the VM.
"""

from __future__ import annotations

import base64
import contextlib
import json
import os
import shlex
import subprocess
import sys
import threading
import time
from pathlib import Path
from typing import NamedTuple

# The action model's frames, built as the headless harness builds them.
sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "headless-examples"))
import real_apps  # noqa: E402

# How often a listing that changed under its cursor is read again from its start.
LISTING_ATTEMPTS = 6
# Base64 characters per write_home_file command: a multiple of 4, so each piece decodes alone.
WRITE_CHUNK = 64 * 1024


# What the tool says of a VM or an account another of its commands still holds, and how long
# each further try waits first: a little over seven seconds in all.
BUSY = "is busy with another tilo-vm command"
BUSY_WAITS = (0.5, 1.0, 2.0, 4.0)


class VmError(RuntimeError):
    """A tilo-vm command failed; carries its output for the report."""

    def reason(self) -> str:
        """The innermost `error ...` line, without tilo-vm's hints and receipt."""
        lines = [l.strip() for l in str(self).splitlines() if "error" in l]
        return (lines[-1] if lines else str(self).splitlines()[0])[:400]


def address(row: dict) -> tuple[str, str]:
    """The resource and the action a listed row invokes."""
    found = row["action"]["address"]
    return found["resource"], found["action"]


def label(row: dict) -> str:
    """What a listed row's action is called where a person picks it."""
    return row["action"].get("action_label") or ""


def opens(row: dict, app: str) -> bool:
    """Whether `row` is the workspace's open of the installed app `app`."""
    return row["provider"].startswith("workspace:") and address(row) == (f"app.{app}", "open")


def mentions(row: dict, words: list[str]) -> bool:
    """Whether `row` mentions every one of `words`: its app, its resource or its action."""
    action, resource = row["action"], row.get("resource") or {}
    said = [str(text).lower() for text in (
        row.get("app_id"), resource.get("id"), resource.get("label"), resource.get("kind"),
        action["address"]["resource"], action["address"]["action"], action.get("action_label"),
        *(action.get("keywords") or []))]
    return all(any(word in text for text in said) for word in words)


def listed(ask, query: str = "") -> list[dict]:
    """Every catalogue row with an action the session lists for `query`. The session narrows
    to the query's first word, and its other words narrow what it answered. `ask` sends one
    action frame to the session's control socket and answers the frame that came back. A
    listing that changed while it was paged is read again from its start."""
    words = query.lower().split()
    for _ in range(LISTING_ATTEMPTS):
        try:
            rows = real_apps.catalogue(ask, words[0] if words else "")
        except real_apps.Refused as exc:
            if exc.code != "stale_revision":
                raise VmError(f"the action listing was refused: {exc}") from exc
            continue
        return [row for row in rows if row.get("action") and mentions(row, words[1:])]
    raise VmError(f"the action listing changed on each of {LISTING_ATTEMPTS} reads while it was paged")


def ended(status) -> bool:
    """Whether an invocation's status can no longer change: `Completed`, `Failed` or
    `Cancelled`, each a map; `"Accepted"` is still going."""
    return isinstance(status, dict)


def completed(status) -> dict:
    """The output of an invocation that completed; any other status raises, naming it."""
    if not (isinstance(status, dict) and "Completed" in status):
        raise VmError(f"the action did not complete: {status!r}")
    return status["Completed"]["output"]


class Invoked(NamedTuple):
    """An admitted invocation: its id, and where it stood when last asked."""
    invocation: str
    status: object


def invoked(ask, provider: str, resource: str, action: str, args: dict | None = None, *,
            confirmed: bool = False, wait_ms: int = 0) -> Invoked:
    """Invoke `resource`'s `action` of `provider`, answered once it is admitted, or, with
    `wait_ms`, once it ended within that long. A refusal raises, with its code."""
    frame = real_apps.invocation(provider, resource, action, args, wait_ms=wait_ms or None,
                                 confirmed=confirmed)
    try:
        status = real_apps.receipt(ask(frame))
    except real_apps.Refused as exc:
        raise VmError(f"{exc.code}: {provider} {resource}#{action} was refused: {exc.message}") from exc
    invocation = frame["message"]["Invoke"]["invocation"]
    deadline = time.monotonic() + wait_ms / 1000
    while wait_ms and not ended(status) and time.monotonic() < deadline:
        status = observed(ask, invocation, max(1, int((deadline - time.monotonic()) * 1000)))
    return Invoked(invocation, status)


def observed(ask, invocation: str, wait_ms: int = 0):
    """Where `invocation` stands now, as a receipt's status; `wait_ms` holds the answer until
    it moves on. A followed read that answered has completed with its answer as its value; one
    still going, or an operation partway, is `"Accepted"`."""
    message = {"correlation": 1, "invocation": invocation}
    if wait_ms:
        message["wait_ms"] = wait_ms
    answer = ask(real_apps.frame({"Observe": message}))["message"]["Update"]
    state = answer.get("state")
    if state is None:
        raise VmError(f"unknown_invocation: the session follows no invocation {invocation}")
    update = state["update"]
    kind = update["state"]
    if kind == "item" and state.get("read_answered"):
        return real_apps.Status({"Completed": {"output": {"value": update.get("value")}}})
    if kind == "succeeded":
        return real_apps.Status({"Completed": {"output": update["output"]}})
    if kind == "failed":
        return real_apps.Status({"Failed": {"error": update["error"]}})
    if kind == "cancelled":
        return real_apps.Status({"Cancelled": {"message": update.get("message")}})
    return "Accepted"


def first_json(text: str):
    try:
        return json.loads(text)
    except json.JSONDecodeError:
        pass
    lines = text.splitlines()
    for index, line in enumerate(lines):
        if line.lstrip().startswith(("{", "[")):
            # CLI receipts and bracket-prefixed progress lines can surround a
            # complete, pretty-printed JSON document. A log line is not a response.
            try:
                return json.JSONDecoder().raw_decode("\n".join(lines[index:]).lstrip())[0]
            except json.JSONDecodeError:
                # Only a complete bracketed progress line may be skipped. Once a
                # document begins, never mistake one of its nested values for it.
                stripped = line.strip()
                if (stripped.startswith("[") and stripped.endswith("]")
                        and stripped[1:2].isalpha()
                        and not any(char in stripped[1:-1] for char in '[]{}"')):
                    continue
                break
    raise VmError(f"no JSON in output: {text[:400]!r}")


def command_failure(stdout: str, stderr: str) -> str:
    """Prefer the CLI's structured error over build progress on stderr."""
    decoder = json.JSONDecoder()
    for stream in (stdout, stderr):
        offset = 0
        for line in stream.splitlines(keepends=True):
            if line.lstrip().startswith("{"):
                try:
                    value, _ = decoder.raw_decode(stream[offset:].lstrip())
                except json.JSONDecodeError:
                    pass
                else:
                    if isinstance(value, dict) and isinstance(value.get("error"), str):
                        return value["error"].strip()
            offset += len(line)
    return (stderr or stdout).strip()


class TiloVm:
    def __init__(self, binary: str, vm: str, account: str, log: Path):
        self.binary = binary
        self.vm = vm
        self.account = account
        self.log = log
        # Why the account session could not be restarted, once that happened (`restart_session`).
        self.restart_failed: str | None = None

    def run(self, *args: str, timeout: float = 120, check: bool = True,
            account: bool = True, cwd: Path | None = None) -> str:
        env = dict(os.environ, TILO_VM=self.vm)
        if account:
            env["TILO_VM_ACCOUNT"] = self.account
        cmd = [self.binary, *args]
        # The tool holds a VM or an account for the length of one command and refuses
        # the next while it still does, saying to wait and retry: so a refusal
        # of that kind is waited out a few times before it is the answer.
        for wait in (*BUSY_WAITS, None):
            started = time.monotonic()
            try:
                # Account output may be cut at a byte count (R09 reads the session
                # log through `cut -c1-400`), splitting a multi-byte character;
                # one bad byte must not lose the whole check.
                proc = subprocess.run(cmd, env=env, capture_output=True, text=True,
                                      errors="replace", timeout=timeout, cwd=cwd)
            except subprocess.TimeoutExpired as exc:
                self._log(cmd, None, time.monotonic() - started, "", str(exc))
                raise VmError(f"timed out after {timeout}s: {shlex.join(args)}") from exc
            except OSError as exc:
                self._log(cmd, None, time.monotonic() - started, "", str(exc))
                raise VmError(f"could not run {shlex.join(cmd)}: {exc}") from exc
            self._log(cmd, proc.returncode, time.monotonic() - started,
                      proc.stdout, proc.stderr)
            if proc.returncode == 0 or wait is None or BUSY not in proc.stdout + proc.stderr:
                break
            time.sleep(wait)
        if check and proc.returncode != 0:
            said = command_failure(proc.stdout, proc.stderr)
            if len(said) > 1200:
                said = said[:300] + " […] " + said[-900:]
            raise VmError(f"`tilo-vm {shlex.join(args)[:200]}` exited {proc.returncode}: {said}")
        return proc.stdout

    def _log(self, cmd, code, elapsed, out, err):
        with self.log.open("a") as f:
            f.write(f"$ {shlex.join(cmd)}  # exit={code} {elapsed:.2f}s\n")
            for chunk in (out, err):
                if chunk:
                    # Successful build progress keeps its head and tail. Failed
                    # builds need the entire stream: a long exception command
                    # can push the underlying error out of both retained ends.
                    if code == 0 and len(chunk) > 8000:
                        chunk = chunk[:2000] + "\n[…]\n" + chunk[-6000:]
                    f.write(chunk.rstrip() + "\n")

    # -- control socket, semantic half --------------------------------------

    def control_json(self, *args: str, timeout: float = 60):
        return first_json(self.run("control", *args, timeout=timeout))

    def raw(self, op: dict, timeout: float = 60):
        return self.control_json("raw", json.dumps(op), timeout=timeout)

    def state(self) -> dict:
        return self.control_json("state-dump")

    def search(self) -> dict:
        """What the shell's search shows now: `query`, `rows` (each its title, subtitle, kind
        and facts) and whether it still waits for sources (`searching`)."""
        return self.raw({"op": "search_rows"})["answer"]

    def actions(self, query: str = "") -> list[dict]:
        """Every catalogue row with an action the desktop lists for `query`, page after page
        (see `listed`): an open app's own actions can push the window closers past one page,
        and a caller reading one page saw a window with no close action and left it open."""
        return listed(self.raw, query)

    def invoke(self, provider: str, resource: str, action: str, args: dict | None = None, *,
               confirmed: bool = False, wait_ms: int = 0) -> Invoked:
        """Invoke `resource`'s `action` of `provider` (see `invoked`)."""
        return invoked(self.raw, provider, resource, action, args, confirmed=confirmed,
                       wait_ms=wait_ms)

    def invoke_row(self, row: dict, args: dict | None = None, *, confirmed: bool = False,
                   wait_ms: int = 0) -> Invoked:
        """Invoke what the listed `row` offers (see `invoked`)."""
        return self.invoke(row["provider"], *address(row), args, confirmed=confirmed,
                           wait_ms=wait_ms)

    def open(self, app: str) -> Invoked:
        """Open the installed app `app` through the workspace's open row for it; an app the
        session does not list yet raises `unknown_action`."""
        row = next((row for row in self.actions(app) if opens(row, app)), None)
        if row is None:
            raise VmError(f"unknown_action: the session offers no app {app}")
        return self.invoke_row(row)

    def observe(self, invocation: str, wait_ms: int = 0):
        """Where an invocation this desktop admitted stands (see `observed`)."""
        return observed(self.raw, invocation, wait_ms)

    def targets(self) -> list[dict]:
        return self.raw({"op": "list_targets"})["targets"]

    def windows(self) -> list[dict]:
        """The shell's open windows: each with `window` (the mapped window's id), `app_id`, `rect`
        (`[x, y, width, height]`, null while no window of the tab is mapped) and `frames`, how many
        frames that window's client committed."""
        return self.raw({"op": "windows"})["answer"]["windows"]

    # -- control socket, input half (synthetic) -----------------------------

    def control(self, *args: str) -> str:
        return self.run("control", *args)

    # -- real input on the account's seat (uinput through libinput) ------------

    def key(self, *combos: str) -> None:
        self.run("input", "key", *combos)

    def input(self, *args: str) -> str:
        return self.run("input", *args)

    # -- pictures and the account's view of the system -------------------------

    def shot(self, path: Path) -> Path:
        path.parent.mkdir(parents=True, exist_ok=True)
        try:
            self.run("shot", "-o", str(path), timeout=90)
        except VmError:
            # A software-rendered session under load can miss the 15 s snapshot deadline once:
            # take it again once the compositor answers its control socket.
            self.wait_answering(30)
            self.run("shot", "-o", str(path), timeout=90)
        return path

    def snapshot_once(self, path: Path) -> Path:
        """One `tilo-vm shot`, no retry: for a caller that expects it to be refused."""
        path.parent.mkdir(parents=True, exist_ok=True)
        self.run("shot", "-o", str(path), timeout=90)
        return path

    # -- the account's session ---------------------------------------------------

    def restart_session(self, timeout: float = 60) -> None:
        """Restart the account's session on its current generation and wait until its control
        socket answers again: a fresh compositor, unlocked, with no windows open. Counted in
        `requested_restarts`, so the session-restart guard knows this ending was asked for."""
        if getattr(self, "restart_failed", None):
            # A session that one restart could not bring back gets no second one: each would
            # wait out its bounds again, and every check after it with them.
            raise VmError(f"not restarted again: {self.restart_failed}")
        self.requested_restarts = getattr(self, "requested_restarts", 0) + 1
        try:
            self.run("account", "restart", self.account, timeout=300, account=False)
            self.wait_answering(timeout)
        except VmError as exc:
            self.restart_failed = f"restarting the account session failed: {exc.reason()}"
            raise

    def wait_answering(self, timeout: float = 60) -> dict:
        """The state dump, once the account's compositor answers its control socket with at
        least one display."""
        def answering():
            try:
                st = self.state()
            except VmError:
                return None
            outputs = (st.get("workspace_tree") or {}).get("outputs") or {}
            return st if outputs.get("displays") else None

        st = wait_until(answering, timeout, interval=0.5)
        if st is None:
            raise VmError(f"the session's control socket did not answer with a display within {timeout:.0f}s")
        return st

    def wait_catalogue(self, timeout: float = 60) -> None:
        """Once the session answers, until its app catalogue lists Terminal, which every
        image carries: a fresh session publishes the catalogue a few seconds after it
        starts."""
        self.wait_answering(timeout)

        def listed():
            try:
                return any(opens(row, "so.tilo.terminal") for row in self.actions("Terminal"))
            except VmError:
                return False

        if wait_until(listed, timeout, interval=0.5) is None:
            raise VmError(f"the session listed no applications within {timeout:.0f}s")

    def exec(self, script: str, timeout: float = 120, check: bool = True) -> str:
        """Run a POSIX sh script as the account's user, in its session's view."""
        # The guest stops the command at its own --timeout: the one asked for here, else its
        # default would stop it before this side's wait ran out.
        return self.run("account", "exec", "--timeout", str(int(timeout)), "--", "sh", "-c",
                        script, timeout=timeout + 15, check=check)

    def root_exec(self, script: str, timeout: float = 120, check: bool = True) -> str:
        """Run a POSIX sh script as root in the VM: reads of the compositor's /proc entries
        (it is not dumpable, so account exec cannot), or a check's setup of this throwaway VM."""
        return self.vm_cmd("ssh", "--", "sh -c " + shlex.quote(script), timeout=timeout, check=check)

    def account_uid(self) -> int:
        if not hasattr(self, "_uid"):
            self._uid = int(self.exec("id -u").split()[0])
        return self._uid

    def write_home_file(self, rel: str, data: bytes) -> None:
        """Write a file under the account user's home, as that user's apps do."""
        blob = base64.b64encode(data).decode()
        q = shlex.quote(rel)
        # The script travels as one argument, which the kernel caps at 128 KiB: a larger
        # file (the AT-SPI client) goes over in pieces.
        chunks = [blob[i:i + WRITE_CHUNK] for i in range(0, len(blob), WRITE_CHUNK)] or [""]
        for n, chunk in enumerate(chunks):
            first, last = n == 0, n == len(chunks) - 1
            self.exec(f'cd "$HOME" && ' + (f'mkdir -p "$(dirname {q})" && ' if first else '')
                      + f'echo {chunk} | base64 -d {">" if first else ">>"} {q}.acc-tmp'
                      + (f' && mv -f {q}.acc-tmp {q}' if last else ''))

    def vm_cmd(self, *args: str, timeout: float = 900, check: bool = True) -> str:
        # A VM that is no device yet joins the host's person as `tilo-vm vm start` boots it, and
        # a branch, which re-keys as `vm branch` boots it, is paired again: each waits for their
        # yes on the asking card of their own shell there.
        host = HostShell.here(self.log) if args[:1] in (("start",), ("branch",)) else None
        if host is None:
            return self.run("vm", *args, timeout=timeout, check=check, account=False)
        with host.confirming_devices():
            return self.run("vm", *args, timeout=timeout, check=check, account=False)


# Where the host person's own session takes its control (tools/ci/vm-host-person.sh), when the
# run has one: a workstation's person answers their own desktop's card instead.
HOST_CONTROL_ENV = "TILO_HOST_CONTROL"
# The yes on the asking card for adding a device, as the person's shell names it: the card's
# answers are the controls that resolve its asked record (`<record>\x1fapprove\x1fresolve`).
DEVICE_YES = "Add a device"
# The yes on the asking card for revoking one of their devices.
REVOKE_YES = "Revoke a device"
APPROVE = "approve"


class HostShell:
    """The host person's own shell, which confirms each VM tilo-vm adds as their device: the yes
    on its asking card is pressed through the session's control socket, as a person presses it,
    while `tilo-vm vm start` waits for it."""

    def __init__(self, socket: str, log: Path):
        self.socket = socket
        self.log = log

    @classmethod
    def here(cls, log: Path) -> "HostShell | None":
        socket = os.environ.get(HOST_CONTROL_ENV)
        return cls(socket, log) if socket else None

    def ask(self, op: dict):
        cmd = ["tilo-control", "--socket", self.socket, "raw", json.dumps(op)]
        proc = subprocess.run(cmd, capture_output=True, text=True, errors="replace", timeout=30)
        if proc.returncode != 0:
            raise VmError(f"the host's session refused {op['op']}: {(proc.stderr or proc.stdout).strip()}")
        return first_json(proc.stdout)

    def card_yes(self, name: str = DEVICE_YES) -> str | None:
        """The identity of the yes named `name` on an asking card, while one is up."""
        answers = self.ask({"op": "list_targets", "doing": "resolve"})["targets"]
        return next((t["identity"] for t in answers
                     if t.get("name") == name
                     and t.get("identity", "").split("\x1f")[-2:-1] == [APPROVE]), None)

    @contextlib.contextmanager
    def confirming_devices(self, name: str = DEVICE_YES):
        """For as long as the block runs, say yes on every asking card whose yes is `name`: by
        default, adding a device."""
        done = threading.Event()
        thread = threading.Thread(target=self._confirm, args=(done, name), daemon=True)
        thread.start()
        try:
            yield
        finally:
            done.set()
            thread.join(timeout=35)

    def _confirm(self, done: threading.Event, name: str) -> None:
        pressed = None
        while not done.wait(0.5):
            try:
                yes = self.card_yes(name)
                if yes is None or yes == pressed:
                    continue
                self.ask({"op": "click_named", "identity": yes})
                pressed = yes
                with self.log.open("a") as f:
                    f.write(f"# the host's person pressed {name!r} on the asking card\n")
            except (VmError, subprocess.TimeoutExpired, KeyError, OSError) as exc:
                with self.log.open("a") as f:
                    f.write(f"# the host's session: {exc}\n")
                done.wait(2)


def wait_until(predicate, timeout: float, interval: float = 0.5):
    """Poll `predicate` until it is truthy and return its value, else None."""
    deadline = time.monotonic() + timeout
    while True:
        value = predicate()
        if value:
            return value
        if time.monotonic() >= deadline:
            return None
        time.sleep(interval)
