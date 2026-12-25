#!/usr/bin/env python3
"""An app's first hour, walked in the versions its step file names.

A Rust app under `apps/` is deleted only once the tilolang app under `apps/tl/`
does what a person did with it at least as well. What a person did is a walk of
their own: open the app, make something, find it again, look at it in the dark.
This walks that same first hour in each version the step file names — the Rust
one and the tilolang one before the change that retires the Rust app, the
tilolang one alone after it — in headless sessions of their own, and snapshots
every step, so the runs can be put side by side and judged.

One step file per app (`app-walks/<app>.json`) holds the steps, and both
versions are driven by it: the presses, typing, searches and theme changes are
the same, and only the control each version answers to differs, which the step
file names per version. The steps themselves are the app's own; a new app's
walk is a new file, not a new script.

    scripts/headless-examples/app-walk.py notes
    scripts/headless-examples/app-walk.py notes --only tl     # one version
    scripts/headless-examples/app-walk.py --list              # the walks there are

What each step says is OUT/walk.json: for each version, the steps in order,
each with its snapshot, how long the app took to answer, how many notes it
held afterwards, and — where a step expected a control — what the app offered
instead. A step that cannot be walked in a version is recorded as such (the
control is missing, the note never appeared, the file chooser asks something
else) and the walk goes on: what a person finds missing is the finding. A step
that leaves the app's window drawing nothing of the app under its bar is one
too, whatever its waits found: a blank window is a finding in its own right.

The Rust version is the session build's own app (`TILO_NESTED_APPS`,
dist/dev/nested-session-build.sh); the tilolang one is `tilolang build` of the
app's package against that session's runtime, installed beside it as a signed
package. Both run as the image runs them, through the session's launcher and
sandbox: nothing starts an app binary directly and nothing touches this
machine's desktop (lavapipe alone, a private runtime directory, a throwaway
identity).

It needs the session build and the `tilolang` tool, which the nested-session
build makes (or `--build` makes them first, through
TILO_NESTED_SESSION_BUILD_EXEC where this machine has no toolchain).

Usage:
  scripts/headless-examples/app-walk.py notes [--out DIR] [--state DIR]
                                      [--only rust|tl] [--build] [--keep]
"""

from __future__ import annotations

import argparse
import array
import contextlib
import datetime
import fnmatch
import functools
import itertools
import json
import math
import os
import queue
import re
import shutil
import signal
import socket
import stat
import struct
import subprocess
import sys
import tempfile
import threading
import time
import zlib
from collections.abc import Callable
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
# The session this walks and the tools that act in it: the one harness every
# check of a desktop with the tree's apps starts (scripts/headless-examples/real_apps.py).
import real_apps  # noqa: E402
from real_apps import (  # noqa: E402
    BUILD, Failed, Refused, Session, address, as_account, checked_output, prepare, record, run,
    until, window_workspace)


class NotListed(Exception):
    """An action the step reads is not published yet: the app catches up within the step's
    `within`, as it does with typing that commits a moment later. Past that, it is the step's
    finding, said whole."""


WALKS = HERE / "app-walks"
# What a control's identity joins: the record kind it acts on, and the operation,
# in the app's own ids (`apps/tl/<app>/app.ids`). A control that runs an app's
# action and a field that edits a record publish it.
ID_SEP = "\x1f"
FILES_APP = "so.tilo.file-explorer"
FILES_ROOT = "tl:so.tilo.file-explorer:root-rbuvwnu3"
STORE_ROOT = "tl:so.tilo.store:root-r4polcvt"
VARIANTS = ("rust", "tl")
# How long a person waits for an app that is on their device, from asking for it to the frame
# that shows its window: the product's bar for every app. Each walk records the opens that started
# its app (`Walk.opens`), read from the session's own launch timings; the `app-walk/open` check
# holds them to the bar (`--opens`), apart from the walks, which are red for their flows alone.
OPEN_BAR_MS = 100
# The longest a session holds a read for a write (`tilo_actions::remote::MAX_REMOTE_WAIT_MS`): a
# step that waits longer holds its reads again.
HELD_READ_MS = 10_000
# How long a step waits for what it names before it says what it saw instead, unless the step
# names its own `within`: the one bound the steps share, `holds` among them.
STEP_WITHIN = 10.0
# The person's settings, kept by the session's settings provider whether the app that shows
# them is open or not: the appearance every app draws, and the action that changes it.
SETTINGS = "tilo.settings"
APPEARANCE = "settings/appearance"
# The shell's own verbs: a window is focused and closed by the tab it holds.
SHELL = "so.tilo.session"
SHELL_RESOURCE = "desktop:shell"
# What asks the person: a call that needs their yes waits as its asked
# `tilo.invocations` record, which the workspace's invocations read beside the
# calls it kept, and the person answers with the record's own `resolve`. A
# program's file chooser is such a record; its answer is the files chosen.
INVOCATIONS_APP = "tilo.invocations"
ASKED_RESOLVE = "resolve"


def picture_named(name: str) -> bytes:
    """A 64-by-64 PNG in two colours the name decides, so a walk that imports a
    few pictures gives each its own bytes: a person choosing sunset.png and
    dawn.png chooses two photographs, not one file under two names."""
    seed = zlib.crc32(name.encode())
    top = bytes((seed & 0xFF, (seed >> 8) & 0xFF, (seed >> 16) & 0xFF))
    bottom = bytes(255 - colour for colour in top)
    rows = b"".join(
        b"\x00" + (top if y < 32 else bottom) * 64 for y in range(64)
    )

    def chunk(kind: bytes, data: bytes) -> bytes:
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">IIBBBBB", 64, 64, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(rows))
        + chunk(b"IEND", b"")
    )


class PageServer(SimpleHTTPRequestHandler):
    """The pages a walk serves on this machine's loopback, without the request
    each line `http.server` would print into the walk's log."""

    def log_message(self, _format: str, *args) -> None:
        pass


# The stand-in mail server a walk adds a mail account against: the address's own
# domain, the server names a mail program works out from it, the ports it asks
# them on, and the address it takes. The tree's stand-in serves them
# (crates/integrations/account-probe/examples/mail_stand_in.rs), staged the way the
# lounge's mail stories stage one
# (os/containers/tilo-lounge/stories/shell/mail_provider.py).
MAIL_DOMAIN = "story.tilo.test"
MAIL_ADDRESS = f"lab@{MAIL_DOMAIN}"
MAIL_NAMES = [MAIL_DOMAIN, f"imap.{MAIL_DOMAIN}", f"smtp.{MAIL_DOMAIN}"]
MAIL_IMAP = f"127.0.0.1:993"
MAIL_SMTP = f"127.0.0.1:465"
MAIL_PASSWORD = "walks-stand-in"
# The iCloud-shaped double: mail and calendars under one Apple ID and app password, at the
# names Tilo reaches iCloud's own servers by
# (crates/integrations/account-probe/examples/icloud_double.rs).
ICLOUD_ADDRESS = "lab@icloud.com"
ICLOUD_NAMES = ["imap.mail.me.com", "smtp.mail.me.com", "caldav.icloud.com"]
ICLOUD_CALDAV = "127.0.0.1:443"
# The speed test's server, under the name the app declares its reach to
# (crates/integrations/account-probe/examples/speed_double.rs): the endpoints Cloudflare's test
# answers on, over TLS on the port an https request asks.
SPEED_NAME = "speed.cloudflare.com"
LOCAL_HTTPS = "127.0.0.1:443"
MAIL_CA_BUNDLES = (
    "/etc/pki/tls/certs/ca-bundle.crt",
    "/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem",
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/ssl/cert.pem",
)


def at_path(value, path: str):
    """What `path` reads in `value`: a dotted walk into dicts and lists (`#len`
    for how many a list or dict holds), the way the desktop's state is read."""
    path, _, measure = path.partition("#")
    at = value
    for key in path.split("."):
        at = at.get(key) if isinstance(at, dict) else (
            at[int(key)] if isinstance(at, list) and key.isdigit() and int(key) < len(at) else None)
    if measure == "len":
        return len(at) if isinstance(at, (list, dict)) else None
    return at


def asked_rows(reading, *, required=False) -> list:
    """The invocations a workspace's invocations reading holds: the calls the
    dispatch keeps, each as a record of its own, under the first record's `items`
    — a reading answers `records`, each with its record's `value`."""
    records = reading.get("records") if isinstance(reading, dict) else None
    first = records[0] if isinstance(records, list) and records else None
    value = first.get("value") if isinstance(first, dict) else None
    items = value.get("items") if isinstance(value, dict) else None
    if required and (not isinstance(items, list) or len(records) != 1 or any(
            not isinstance(row, dict) or (row.get("id") is not None and not isinstance(row["id"], str))
            or (row.get("asked") is not None and
                (not isinstance(row["asked"], dict) or not row["asked"] or not row.get("id")))
            or row.get("status") not in
            ("waiting", "running", "ended", "failed", "cancelled", "undone") for row in items)):
        raise Failed("the invocations read returned no valid list of calls")
    if required:
        ids = [row["id"] for row in items if row.get("id") is not None]
        if len(ids) != len(set(ids)):
            raise Failed("ambiguous invocation id in the workspace")
    return [row for row in items or [] if isinstance(row, dict)]


def asks_since_start(rows, since_ms: int) -> list:
    """The calls `rows` lists that wait for the person's yes alone and started after `since_ms`,
    in the order the reading lists them: the ones this step's press raised. A step answers
    one at a time, never a call a step before it left waiting."""
    found = []
    for row in rows or []:
        asked = row.get("asked") or {}
        if row.get("status") != "waiting" or not asked or asked.get("files") is not None:
            continue
        started = row.get("started_ms")
        if type(started) is not int:
            raise Failed("missing or invalid start time on a question")
        if started > since_ms:
            found.append(row)
    return found


def answerable_ask(questions) -> dict | None:
    """The only question a yes can answer. A file chooser takes a choice instead."""
    calls = [q for q in questions or [] if (q.get("asked") or {}).get("files") is None]
    if len(calls) > 1:
        raise Failed(f"ambiguous questions waiting: {question_names(calls)}")
    return calls[0] if calls else None


def question_names(rows) -> list:
    """Name the waiting calls without logging their arguments or form contents."""
    return [(row.get("id"), (row.get("asked") or {}).get("action")) for row in rows]


def session_person(session: Session) -> str:
    """The same public identity the walk compares when a device joins."""
    try:
        public = (session.state / "identity/user-identity/pubkey.bin").read_bytes()
    except OSError:
        raise Failed("cannot identify the person in this session") from None
    if len(public) != 32:
        raise Failed("invalid session public identity")
    return public.hex()


def check_question(question: dict, workspace: str, app: str, action: str,
                   words: str | None, resolution: str, person: str, since_ms: int,
                   *, chooser=False) -> None:
    """Check both who asked and what they asked for. All program permissions share
    session.asks#answer, so the program and the exact question must both match."""
    asked = question["asked"]
    invocation = question.get("id")
    at = asked.get("record") or {}
    if (not isinstance(invocation, str) or not invocation or "/" in invocation or "\x1f" in invocation
            or not isinstance(at, dict) or at.get("record") != invocation
            or at.get("workspace") != workspace
            or asked.get("workspace") != workspace):
        raise Failed(f"the question does not name its own record in this workspace: {invocation!r}")
    by = asked.get("by") or {}
    program = action == "session.asks#answer"
    role, field = ("program", "app_id") if program else ("app", "app")
    if not isinstance(by, dict) or set(by) != {role} or not isinstance(by[role], dict):
        raise Failed(f"expected the {role} role on {invocation}")
    # with_questions adds either a synthetic app/program row or the card
    # on the person's recorded invocation. Its description may use the
    # resource instead of the provider (described_action).
    caller = question.get("by")
    if (question.get("person") != person or not isinstance(caller, dict)
            or (caller.get("kind"), caller.get("id")) not in (("person", person), (role, app))):
        raise Failed("question for another person or caller")
    asked_at = asked.get("askedAtMs")
    now = int(time.time() * 1000)
    if (type(asked_at) is not int or not since_ms < asked_at <= now
            or question["started_ms"] > now):
        raise Failed("question outside this step")
    described = question.get("action")
    # The shell provides session.asks on its own link. A recorded call can
    # name that provider while the attached question still names session.asks.
    shell_answer = program and caller["kind"] == "person" and described == f"{SHELL_APP}#answer"
    if described != action and not shell_answer:
        resource, _, verb = str(described).rpartition("#")
        if chooser:
            expected = caller["kind"] == "person" and re.fullmatch(r"chooser:[0-9]+:[0-9]+", resource)
        else:
            expected = (resource == f"app.network:{workspace}:{app}" if program
                        else resource.startswith(f"tl:{app}:"))
        if not expected or verb != action.split("#")[1]:
            raise Failed(f"invocation {described!r} and question {action!r} disagree for {app}")
    requester = by[role].get(field)
    actual = asked.get("action")
    if (requester != app or asked.get("app") != ("session.asks" if program else app)
            or actual != action or not isinstance(asked.get("verb"), str)
            or (words is not None and asked.get("words") != words)):
        raise Failed(f"expected {action} from {app} with words {words!r}, "
                     f"got {actual!r} from {requester!r} on {invocation}")
    files = asked.get("files", True)
    wrong_kind = not isinstance(files, dict) if chooser else files is not None
    if (asked.get("answeredBy", True) is not None or wrong_kind
            or asked.get("takes") != [] or asked.get("choices") != []
            or not isinstance(asked.get("offers"), list) or resolution not in asked["offers"]):
        raise Failed(f"{invocation} does not offer {resolution!r} alone")


def chooser_device(session, person):
    own = (session.state_dump().get("peers") or {}).get("own") or {}
    device = own.get("publisher")
    if (not isinstance(device, str) or not re.fullmatch("[0-9a-f]{64}", device)
            or own.get("user") != person or own.get("agent", False) is not False):
        raise Failed("unknown device or person for the file choice")
    return device


def check_file_scope(asked, device, path, mode):
    """FilesAsked permits one selection even when more are allowed. A folder
    and a suggested save name are picker defaults, not the person's choice."""
    if asked["record"].get("device") != device:
        raise Failed("file question for another or unknown device")
    files = asked["files"]
    if (asked.get("offers") != ["approve", "decline"] or asked.get("pressed") is not None
            or asked.get("form", []) != [] or asked.get("destructive", False) is not False
            or asked.get("retry") is not None or asked["verb"] != ""
            or files.get("mode") != mode or type(files.get("many")) is not bool
            or not isinstance(files.get("types"), list)
            or any(files.get(k) is not None and not isinstance(files[k], str)
                   for k in ("folder", "name"))):
        raise Failed("unexpected file choice")
    if mode == "save":
        suggested = files.get("name")
        if (files["many"] or not suggested
                or Path(suggested).suffix.lower() != path.suffix.lower()):
            raise Failed("unexpected export type")
    matches = not files["types"]
    for kind in files["types"]:
        if (not isinstance(kind, dict) or not isinstance(kind.get("label"), str)
                or not isinstance(kind.get("patterns"), list)
                or any(not isinstance(p, str) or not re.fullmatch(r"\*\.[^.*?\[\]/]+", p)
                       for p in kind["patterns"])):
            raise Failed("invalid chooser filter")
        # The portal only projects extensions. MIME-only filters have no patterns.
        if not kind["patterns"] or "*" + path.suffix.lower() in kind["patterns"]:
            matches = True
    if not matches:
        raise Failed("the file does not match the chooser's types")


def choice_delivered(session, workspace, ident):
    """Observe the original invocation. A resolve receipt alone only proves admission."""
    request = real_apps.frame({"Observe": {"correlation": 1, "invocation": ident}})
    reply = session.control(request)
    try:
        body = reply["message"]["Update"]
        update = body["state"]["update"]
        if (type(reply["version"]) is not int or type(body["correlation"]) is not int
                or reply != real_apps.frame({"Update": {"correlation": 1, "invocation": ident,
                                                        "state": {"update": update}}})):
            raise Failed("mismatched chooser update")
    except (KeyError, TypeError) as error:
        raise Failed("missing chooser outcome") from error
    if update == {"state": "succeeded", "invocation": ident, "output": {}}:
        return True
    if update == {"state": "accepted", "invocation": ident} or update == {
            "state": "progress", "invocation": ident, "sequence": 1, "phase": "asked",
            "completed": None, "total": None, "message": f"{workspace}/{ident}"}:
        return False
    raise Failed("the file chooser did not complete successfully")


class LocalMailServer:
    """The tree's stand-in mail server, run beside the walk's session as the
    provider of the address a mail account is added against: the server names in
    `/etc/hosts`, its IMAP and SMTP sockets on the ports a mail program asks a
    domain's own servers on, and its certificate in the machine's trust bundles,
    which is what the session's own connection checks it against. Root stages
    it, as the lounge's stories stage a mail provider, and takes it out again
    when the walk ends."""

    program = "mail-stand-in"
    program_env = "TILO_MAIL_STAND_IN"
    address = MAIL_ADDRESS
    names = MAIL_NAMES
    serving_says = "mail stand-in: IMAP at"

    def __init__(self, out: Path, password: str = MAIL_PASSWORD):
        self.dir = out
        self.dir.mkdir(parents=True, exist_ok=True)
        self.password = password
        self.password_file = self.dir / "password"
        self.certificate = self.dir / "certificate.pem"
        self.log = self.dir / "double.log"
        self.proc: subprocess.Popen | None = None
        self.hosts = Path("/etc/hosts")
        self.hosts_before: bytes | None = None
        # Each bundle the certificate joined, and what it held before.
        self.trusted: list[tuple[Path, bytes]] = []

    def binary(self) -> Path:
        for candidate in (os.environ.get(self.program_env),
                          str(BUILD / "bin" / self.program)):
            if candidate and Path(candidate).is_file() and os.access(candidate, os.X_OK):
                return Path(candidate)
        raise Failed(f"no {self.program} to run: the nested-session build stages it as "
                     f"bin/{self.program}, or name it with {self.program_env}")

    def served(self) -> list[str]:
        """The listeners beyond IMAP and SMTP this provider serves on."""
        return []

    def stage(self) -> dict:
        if os.geteuid() != 0:
            raise Failed("staging the mail provider takes root: /etc/hosts, the trust "
                         "bundles and the mail ports (the walk's check runs as root)")
        self.password_file.write_text(self.password + "\n")
        self.password_file.chmod(0o600)
        self.name_itself()
        try:
            self.start()
            self.trust()
        except BaseException:
            self.stop()
            raise
        return {"address": self.address, "password": self.password,
                "imap": MAIL_IMAP, "smtp": MAIL_SMTP, "log": str(self.log)}

    def name_itself(self) -> None:
        self.hosts_before = self.hosts.read_bytes()
        block = ["", "# a walk's mail provider, at this machine's own loopback"]
        block += [f"127.0.0.1 {name}" for name in self.names]
        self.hosts.write_bytes(self.hosts_before + ("\n".join(block) + "\n").encode())

    def start(self) -> None:
        argv = [str(self.binary()), "--login", self.address,
                "--password-file", str(self.password_file),
                "--write-certificate", str(self.certificate),
                "--imap", MAIL_IMAP, "--smtp", MAIL_SMTP, *self.served()]
        for name in self.names:
            argv += ["--name", name]
        with self.log.open("w") as said:
            self.proc = subprocess.Popen(argv, stdout=said, stderr=subprocess.STDOUT,
                                         start_new_session=True)

        def serving() -> str | None:
            text = self.log.read_text(errors="replace") if self.log.is_file() else ""
            if self.serving_says in text:
                return text
            if self.proc is not None and self.proc.poll() is not None:
                raise Failed(f"{self.program} exited: {text[-1500:]}")
            return None

        until_value(f"{self.program} to answer", serving, 60, 0.1)

    def trust(self) -> None:
        certificate = self.certificate.read_bytes()
        present = [Path(path) for path in MAIL_CA_BUNDLES if Path(path).exists()]
        if not present:
            raise Failed(f"this machine has no CA bundle among {MAIL_CA_BUNDLES}")
        for path in present:
            bundle = path.resolve()
            before = bundle.read_bytes()
            self.trusted.append((bundle, before))
            bundle.write_bytes(before + b"\n" + certificate)

    def stop(self) -> None:
        if self.proc is not None and self.proc.poll() is None:
            try:
                os.killpg(self.proc.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            try:
                self.proc.wait(15)
            except subprocess.TimeoutExpired:
                with contextlib.suppress(ProcessLookupError):
                    os.killpg(self.proc.pid, signal.SIGKILL)
                self.proc.wait(5)
        self.proc = None
        if self.hosts_before is not None:
            with contextlib.suppress(OSError):
                self.hosts.write_bytes(self.hosts_before)
            self.hosts_before = None
        for bundle, before in self.trusted:
            with contextlib.suppress(OSError):
                bundle.write_bytes(before)
        self.trusted.clear()


class ICloudDouble(LocalMailServer):
    """An iCloud account's provider, staged as the stand-in mail server is: its mail servers
    and a calendar server holding one calendar, "Personal", under the same Apple ID and app
    password, at the names Tilo reaches iCloud by."""

    program = "icloud-double"
    program_env = "TILO_ICLOUD_DOUBLE"
    address = ICLOUD_ADDRESS
    names = ICLOUD_NAMES
    serving_says = "icloud double: IMAP at"

    def served(self) -> list[str]:
        return ["--caldav", ICLOUD_CALDAV]


class LocalHttpsServer(LocalMailServer):
    """The speed double's TLS listener, serving either the speed test or a walk's one-shot
    replies at the names the app declares. Staged and removed like the mail provider."""

    program = "speed-double"
    program_env = "TILO_SPEED_DOUBLE"
    serving_says = "speed double: HTTPS at"

    def __init__(self, out: Path, names: list[str], replies: dict | None = None):
        super().__init__(out)
        self.names = names
        self.replies = replies

    def stage(self) -> dict:
        if os.geteuid() != 0:
            raise Failed("staging the HTTPS server takes root: /etc/hosts, the trust "
                         "bundles and https on 443 (the walk's check runs as root)")
        self.name_itself()
        try:
            self.start()
            self.trust()
        except BaseException:
            self.stop()
            raise
        return {"https": f"https://{self.names[0]}", "https_listener": LOCAL_HTTPS,
                "log": str(self.log)}

    def start(self) -> None:
        argv = [str(self.binary()), "--https", LOCAL_HTTPS,
                "--write-certificate", str(self.certificate)]
        if self.replies is not None:
            argv += ["--get-once", json.dumps(self.replies)]
        for name in self.names:
            argv += ["--name", name]
        with self.log.open("w") as said:
            self.proc = subprocess.Popen(argv, stdout=said, stderr=subprocess.STDOUT,
                                         start_new_session=True)

        def serving() -> str | None:
            text = self.log.read_text(errors="replace") if self.log.is_file() else ""
            if self.serving_says in text:
                return text
            if self.proc is not None and self.proc.poll() is not None:
                raise Failed(f"{self.program} exited: {text[-1500:]}")
            return None

        until_value(f"{self.program} to answer", serving, 60, 0.1)


def until_value(what: str, check, deadline: float = 30.0, step: float = 0.1):
    """`until`, with the deadline named per call: every step here is bounded by
    what a person would wait, and a control that never comes is a finding. A wait
    for what a failed step of the walk already waited out does not wait again."""
    waited_by = never_came.get(what)
    if waited_by is not None:
        raise Failed(f"not reached: step {waited_by!r} waited for {what} and it never came")
    return until(what, check, deadline, step)


#: How long a step waits for a control or words once a step before it in the walk failed. A walk
#: is most often run on an app that is broken, again and again until it is not, and a failed step
#: tends to leave what the steps after it look for unmade: each would wait out its whole patience
#: for it. A step that does not hang on the failure still finds what it looks for in this time.
CUT_PATIENCE = 5.0

#: How long a wheel turn's own frame takes to be drawn: a list is read after it, never before, so
#: a turn that moved the list is not taken for one that did not and turned again.
TURN_FRAME_WITHIN = 0.25

#: How long the turn that found the list's end waits for its window to draw one anyway: a busy
#: machine may draw it late, and a frame it never draws is the end the wheel turns back at.
TURN_END_WITHIN = 2.0

#: The step whose failure cut the patience of the steps after it (`CUT_PATIENCE`), or None.
patience_cut_by: str | None = None

#: What a failed step of the walk timed out waiting for, each by that step: an app that never
#: published its actions, a window that never opened. A later wait for the same thing fails at once.
never_came: dict[str, str] = {}

#: How `until` words a wait that ran out, before the wait's own words.
TIMED_OUT = "timed out waiting for "


def patience(seconds: float) -> float:
    """A wait for what a person looks for: `seconds`, or less once a step of the walk failed."""
    return seconds if patience_cut_by is None else min(seconds, CUT_PATIENCE)


def until_shown(what: str, check, deadline: float = 30.0, step: float = 0.1):
    """`until_value` for what a person looks for on screen: a control, a row, a search's
    answer. Its patience is cut once a step of the walk failed (`patience`)."""
    return until_value(what, check, patience(deadline), step)


#: The shortest words a later step looks for that are matched against what a failed step typed:
#: shorter ones ("OK", "Hi") stand for too much else to say one step hangs on another.
SHORTEST_HELD_WORDS = 4


def typed_by(ops: list, variant: str) -> list[str]:
    """What a step's ops type: the state it makes that a step after it may look for."""
    typed = []
    for op in ops:
        if isinstance(op, dict) and "type" in op:
            with contextlib.suppress(Failed):
                text = pick(op["type"], variant)
                if isinstance(text, str):
                    typed.append(text)
    return typed


def looked_for(ops: list) -> list[str]:
    """Every word a step's ops name but what they type and the keys they press: the controls,
    rows, words and searches the step looks for."""
    words: list[str] = []

    def gather(value, key=None):
        if key in ("type", "key"):
            return
        if isinstance(value, str):
            words.append(value)
        elif isinstance(value, dict):
            for inner, held in value.items():
                gather(held, inner)
        elif isinstance(value, list):
            for held in value:
                gather(held)

    for op in ops:
        gather(op)
    return words


def hangs_on(looked: list[str], unmade: dict[str, str]) -> tuple[str, str] | None:
    """The first word of `looked` that is part of text a step failed to type (`unmade`, each
    text by the step that should have typed it), with that step; None when the step looks for
    nothing a failed step should have made."""
    for word in looked:
        if len(word) < SHORTEST_HELD_WORDS:
            continue
        for typed, by in unmade.items():
            if word in typed or (len(typed) >= SHORTEST_HELD_WORDS and typed in word):
                return word, by
    return None


def held_workspace(session: Session) -> str | None:
    """The workspace in front that this computer holds: the shell shows one of its own
    until its daemon names the workspace the person starts in, and that stand-in is no
    workspace to act in — its folder is not in the mount and its records read as none.
    ``None`` while no held workspace is in front."""
    state = session.state_dump() or {}
    active = (state.get("workspace_tree") or {}).get("active")
    held = {row.get("workspace") for row in state.get("held_workspaces") or []}
    return active if active and active in held else None


def machine_acl(state: Path) -> Path:
    """The capability list the machine's files daemon enforces, in this walk's state: the tree's
    shipped list seeds it, as it seeds a device's ``/var/lib/tilo/fs-capabilities.json``.

    The session decides the list its mount enforces and the daemon keeps what it was told for
    the mount's next start (``crates/core/fs/src/caps_file.rs``). Pointing ``--acl`` at the
    tree's own copy would write the session's list into the tree a build's provenance is of
    (``dist/dev/build-provenance.sh``), and the next session's prepare would refuse the build it
    was given; a list kept here belongs to the device the walk is. ``dist/dev/nested-session.sh``
    keeps its list the same way."""
    path = state / "files/fs-capabilities.json"
    if not path.is_file():
        path.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(REPO / "os/usr/share/tilo/fs-capabilities.json", path)
    return path


class MachineFiles:
    """The machine's files daemon, started the way a device's service starts it.

    The walk's session runs as the person, as a seat's does, and a FUSE mount by an ordinary
    account is refused where the machine gives the person no fusermount3 privilege. So the
    daemon is the machine's, as it is on a device: root, mounting the person's workspace at
    ``/var/workspace`` with them as its owner and the device's capability list in force, seeded
    from the shipped one (``machine_acl``), its document-media socket group-connectable by the
    launcher. The session is told ``TILO_SESSION_MACHINE_FILES`` and uses what this serves
    instead of starting one of its own (``dist/dev/nested-session.sh``).

    The machine's start waits for the person's identity, which the session mints as it comes
    up: the daemon presents that identity, so it starts beside the session and the session
    waits for it (the blob socket and pid below) before it starts the desktop. A daemon that
    fails ends the walk at once with what it said (``failure``): the session was told to
    rely on it, and a session waiting out its start would only report a timeout. Only a
    caller that is root and named a session account starts one; a walk on a developer's own
    desktop keeps the session's own daemon."""

    #: Where the daemon announces its main pid, as a service manager announces a unit's: the
    #: session reads it to record the login's files endpoint.
    PIDFILE = Path("/run/tilo/fs.pid")
    #: Why the daemon did not start, when it did not: the session reads it and serves its own
    #: workspace instead of waiting out the socket.
    FAILED = Path("/run/tilo/fs.failed")
    #: Where the daemon serves document media, and the workspace it mounts.
    BLOB_SOCKET = Path("/run/tilo/fs-blobs.sock")
    WORKSPACE = Path("/var/workspace")
    MOUNTS = Path("/proc/self/mounts")
    #: How long the machine may take to start its daemon: the session mints an identity first.
    START_WITHIN = 300.0

    def __init__(self, state: Path, out: Path, apps: str = "",
                 tapps: list[Path] | tuple = ()):
        self.state = state
        self.out = out
        #: The session's apps and the walk's tilolang packages, which the daemon serves from
        #: its own store.
        self.apps = apps
        self.tapps = list(tapps)
        self.account = real_apps.session_account()
        if self.account is not None and self.account.pw_uid == 0:
            raise Failed("the machine's workspace needs a non-root session account")
        self.proc: subprocess.Popen | None = None
        self.log = None
        self.thread: threading.Thread | None = None
        self.stopping = threading.Event()
        #: Why the machine's daemon did not start, for the walk's report; None when it did.
        self.trouble: str | None = None

    def env(self) -> dict:
        """What the session is told so it uses the machine's workspace, and serves none."""
        return {"TILO_SESSION_MACHINE_FILES": "1",
                "TILO_WORKSPACE_ROOTS": str(self.WORKSPACE),
                "TILO_FS_BLOB_SOCKET": str(self.BLOB_SOCKET)}

    def start(self) -> dict:
        """Begin starting the machine's daemon, and what the session is told of it.

        A device's files daemon serves its person's logins, so a session signed in again on
        the same state reaches the daemon already serving it. A second daemon on the same
        cache cannot open its database, which the first holds (`_launch`): its sign-in would
        be told the workspace never came."""
        if self.account is None:
            return {}
        if (self.proc is not None and self.proc.poll() is None) or (
                self.thread is not None and self.thread.is_alive()):
            return self.env()
        # A daemon an earlier login left ended: let its process, log and markers go before
        # another serves the same mount.
        if self.log is not None:
            self.log.close()
            self.log = None
        self.proc = None
        self.trouble = None
        with contextlib.suppress(OSError):
            self.FAILED.unlink(missing_ok=True)
        self.thread = threading.Thread(target=self._serve, name="walk-machine-files",
                                       daemon=True)
        self.thread.start()
        return self.env()

    def _serve(self) -> None:
        try:
            self._await_identity()
            if self.stopping.is_set():
                return
            self._launch()
        except BaseException as error:  # the walk reports it, and serves its own workspace
            self.trouble = str(error)
            with contextlib.suppress(OSError):
                self.FAILED.write_text(f"{error}\n")
            print(f"==> the machine's files workspace did not start: {error}", file=sys.stderr)

    def _await_identity(self) -> None:
        """Wait for the person's identity, which the session mints: the daemon presents it and
        starts nowhere without it.

        The key stays the session account's, owner-only, as the image provisions it: root reads
        it through its own privilege where it needs to, and no group is given it."""
        certs = self.state / "identity/device/certs"
        deadline = time.monotonic() + self.START_WITHIN
        while not any(certs.glob("*.bin")):
            if self.stopping.is_set():
                return
            if time.monotonic() >= deadline:
                raise Failed(f"the session minted no identity at {certs}")
            time.sleep(0.1)

    def mounted(self) -> bool:
        """Find the machine's mount without asking it for attributes. It refuses root,
        and a disconnected mount cannot answer even its owner. The fixed mount point
        needs no octal escapes in the kernel's list."""
        point = os.fsencode(self.WORKSPACE)
        rows = (line.split() for line in self.MOUNTS.read_bytes().splitlines())
        entries = [row for row in rows if len(row) >= 2 and row[1] == point]
        if not entries:
            return False
        if (len(entries) != 1 or len(entries[0]) < 3 or entries[0][0] != b"quickfs"
                or entries[0][2].split(b".", 1)[0] != b"fuse"):
            raise Failed(f"unexpected mount at {self.WORKSPACE}")
        return True

    def directory_ready(self, folder: Path) -> bool:
        """A folder in the mount is ready when the session account can see it there."""
        if not self.mounted():
            return False
        probe = subprocess.run([*as_account(self.account), "test", "-d", str(folder)],
                               capture_output=True, text=True, timeout=30)
        if probe.returncode == 1 and not probe.stderr:
            return False
        if probe.returncode:
            raise Failed(f"could not check {folder} as the session account: {probe.stderr.strip()}")
        return True

    def unmount(self) -> None:
        if self.mounted():
            detached = subprocess.run(
                ["umount", "--lazy", "--no-canonicalize", "--", str(self.WORKSPACE)],
                capture_output=True, text=True, timeout=30)
            # The daemon also auto-unmounts on exit.
            if self.mounted():
                raise Failed(f"could not unmount {self.WORKSPACE}: {detached.stderr.strip()}")

    def _launch(self) -> None:
        logs = self.out / "logs"
        logs.mkdir(parents=True, exist_ok=True)
        (self.state / "files/cache").mkdir(parents=True, exist_ok=True)
        argv = [
            str(BUILD / "bin/fs"), "serve",
            "--mount-point", str(self.WORKSPACE),
            # This state's own cache: the image's /var/cache/quick-fs is the store a device's
            # quick-fs service holds open, and a second daemon on it dies on its database's lock
            # (a session started again beside the one before it, which is the walk's restart).
            "--cache-dir", str(self.state / "files/cache"),
            "--storage-sock", "/run/tilo/fs-storage/storage.sock",
            "--blob-sock", str(self.BLOB_SOCKET),
            "--acl", str(machine_acl(self.state)),
            "--member", "person:local",
            "--backend", "fuse",
            "--native-owner", f"{self.account.pw_uid}:{self.account.pw_gid}",
        ]
        env = {**os.environ,
               "TILO_IDENTITY_ROOT": str(self.state / "identity"),
               # The login's sockets, so the mount dials the session's workspace service as
               # the login's daemon would; the seat's directory is the one the session gets.
               "XDG_RUNTIME_DIR": (os.environ.get("TILO_SESSION_RUNTIME")
                                   or f"/run/user/{self.account.pw_uid}"),
               "TILO_MACHINE": "hosted",
               "RUST_LOG": os.environ.get("RUST_LOG", "warn,tilo_fs=info")}
        # What a daemon the walk before this one left behind: a mount that answers nothing
        # cannot be mounted over, and a socket with no server would pass for one.
        self.unmount()
        self.BLOB_SOCKET.unlink(missing_ok=True)
        self.log = (logs / "machine-files.log").open("w")
        self.proc = subprocess.Popen(argv, stdout=self.log, stderr=subprocess.STDOUT,
                                     env=env, start_new_session=True)
        self.PIDFILE.write_text(f"{self.proc.pid}\n")
        until("the machine's document media socket",
              lambda: self.BLOB_SOCKET.is_socket()
              or (self.proc.poll() is not None and self._died()), 120.0, 0.1)
        until("the machine's workspace mount",
              lambda: (self.proc.poll() is not None and self._died())
              or self.directory_ready(self.WORKSPACE), 120.0, 0.1)

    def _died(self):
        """The daemon ended, so the wait for its socket cannot be met: raise what it said."""
        said = self.log_path().read_text(errors="replace") if self.log_path().is_file() else ""
        raise Failed(f"the machine's files daemon ended ({self.proc.returncode}): {said[-1200:]}")

    def log_path(self) -> Path:
        return self.out / "logs" / "machine-files.log"

    def failure(self) -> str | None:
        """Why the machine's daemon did not start, once it did not: a session told to rely
        on it must not wait out its start for a workspace that never comes, nor walk as
        though it had one."""
        return self.trouble

    def stop(self) -> None:
        """End the machine's daemon and unmount its workspace, as a walk that ends leaves neither."""
        if self.account is None:
            # No machine was started: the session served its own, and this machine's own
            # workspace (a developer's desktop) is not the walk's to unmount.
            return
        self.stopping.set()
        proc = self.proc
        if proc is not None and proc.poll() is None:
            with contextlib.suppress(ProcessLookupError):
                os.killpg(proc.pid, signal.SIGTERM)
            try:
                proc.wait(30)
            except subprocess.TimeoutExpired:
                with contextlib.suppress(ProcessLookupError):
                    os.killpg(proc.pid, signal.SIGKILL)
                proc.wait(10)
        self.proc = None
        for marker in (self.PIDFILE, self.FAILED):
            with contextlib.suppress(OSError):
                marker.unlink(missing_ok=True)
        try:
            self.unmount()
        except (Failed, OSError, subprocess.SubprocessError) as error:
            # Finish stopping the other services and keep the walk's report.
            print(f"==> workspace cleanup failed: {error}", file=sys.stderr)
        if self.log is not None:
            self.log.close()
            self.log = None


def daemon_ask(socket_path: Path, path: str, args: dict,
               within: float = 20.0) -> tuple[dict, int | None]:
    """Ask this computer's daemon one of its own actions over its native endpoint, as the
    account this process runs as, and answer what the action answered and the descriptor the
    answer carried.

    The request names the typed answer (`so.tilo.mcp`), so the action's own answer comes back as
    data rather than as the words it is said with; `tilo_do` wraps it with the call it made, and
    that call's answer is what is answered here. A daemon that replaces its endpoint as its
    person's part starts leaves a connection made meanwhile unanswered, and one that is still
    starting has none to make: each try is a connection of its own, until `within`."""
    deadline = time.monotonic() + within
    while True:
        try:
            return asked_once(socket_path, path, args)
        except (TimeoutError, ConnectionError, OSError) as error:
            if time.monotonic() >= deadline:
                raise Failed(f"the machine's daemon answered nothing to {path}: "
                             f"{error}") from None
            time.sleep(0.5)


def asked_once(socket_path: Path, path: str, args: dict) -> tuple[dict, int | None]:
    """[`daemon_ask`], once: one connection, one request, its answer."""
    line = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                       "params": {"name": "tilo_do",
                                  "arguments": {"path": path, "args": args},
                                  # The typed answer, not the words it is said with.
                                  "_meta": {"so.tilo.mcp": {"structured": True}}}})
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as stream:
        # An action the daemon answers answers at once: a request it does not answer is a
        # failure said now, never one the walk waits out.
        stream.settimeout(10)
        stream.connect(str(socket_path))
        stream.sendall((line + "\n").encode())
        answered, handed = b"", []
        while b"\n" not in answered:
            data, ancillary, _flags, _address = stream.recvmsg(
                1 << 16, socket.CMSG_SPACE(4 * 4))
            for level, kind, payload in ancillary:
                if level == socket.SOL_SOCKET and kind == socket.SCM_RIGHTS:
                    fds = array.array("i")
                    fds.frombytes(payload[:len(payload) - (len(payload) % fds.itemsize)])
                    handed.extend(fds)
            if not data:
                break
            answered += data
    said = answered.split(b"\n", 1)[0].decode(errors="replace")
    if not said:
        raise Failed(f"the machine's daemon answered nothing to {path}")
    try:
        answer = json.loads(said)
    except ValueError:
        raise Failed(f"the machine's daemon's answer is not JSON: {said}") from None
    if "error" in answer:
        raise Failed(f"the machine's daemon refused {path}: {said}")
    result = answer.get("result") or {}
    text = "".join(part.get("text") or "" for part in result.get("content") or [])
    if result.get("isError") is True:
        raise Failed(f"the machine's daemon refused {path}: {text or said}")
    # The typed answer the tool carries, else the words it answered them as: the words may say
    # `ok` above the action's own answer.
    typed = result.get("structuredContent")
    said_answer = typed if isinstance(typed, dict) and typed else None
    if said_answer is None:
        if text.startswith("ok\n"):
            text = text[3:]
        try:
            said_answer = json.loads(text) if text else {}
        except ValueError:
            said_answer = {}
    if not isinstance(said_answer, dict):
        said_answer = {}
    # `tilo_do` answers with the action it called, whether it ran, and the action's own answer
    # under `result`; a call that failed says so instead of answering.
    if said_answer.get("status") == "failed":
        raise Failed(f"the machine's daemon refused {path}: {text or said}")
    if isinstance(said_answer.get("result"), dict):
        said_answer = said_answer["result"]
    return said_answer, (handed[0] if handed else None)


#: What a device daemon of the walk logs: its own lines, and what each program it starts says on
#: its error stream (a tilolang process's engine refusal, which nothing else reports), and a
#: listing whose rows took long to build.
DAEMON_LOG = (
    "warn,tilo_runtime=info,tilo::app_output=info,"
    "tilo_app_host::collab_app_broker::action_provider=info"
)

#: What a walk's device daemons take unless the walk's environment says otherwise: no relay. A
#: device on number 0's relays has its endpoint ask the network where it is reached — DNS for the
#: relay it publishes itself at, and a UPnP search over SSDP to the gateway's port — which a walk
#: needs none of: no one dials it from elsewhere, and the session it serves reaches it on this
#: machine's own socket, as `nested-session.sh --headless` relays through nothing. A walk whose
#: devices must reach each other elsewhere names `TILO_RELAY` (and `TILO_LAN_NETWORKS`).
OFFLINE = {"TILO_RELAY": "none"}


def official_registry_owner() -> str:
    """The key the official store's catalogue is signed with, as `os/publication.env` names it."""
    for line in (REPO / "os/publication.env").read_text().splitlines():
        key, _, value = line.partition("=")
        if key == "TILO_OFFICIAL_REGISTRY_OWNER_PUBKEY" and len(value) == 64:
            return value
    raise Failed("os/publication.env names no TILO_OFFICIAL_REGISTRY_OWNER_PUBKEY")


class MachineDaemon:
    """This computer's device daemon, started the way Tilo OS's system unit starts it, and the
    login that starts the session as the person.

    On Tilo OS the daemon is the system's: root runs it, every account reaches its socket, and
    the login starts a person's desktop with the link the daemon answers the sign-in with, never
    a daemon of the person's own. The walk plays that login through the daemon's own actions, as
    `pam_tilo` does: root says the session account signed in, the account founds its person with
    its first `tilo` command, and root says it signed in again, taking the connection the answer
    carries and handing it to the session as an inherited descriptor named in
    `TILO_SHELL_LINK_FD`, as the PAM module does.

    The daemon keeps the person's workspaces and records in root-owned system state, as a device
    does; the session changes them only through the link."""

    #: The system unit's runtime directory (`RuntimeDirectory=tilo-runtime`), which the image's
    #: tmpfiles/systemd makes and the walk makes for it.
    RUNTIME = Path("/run/tilo-runtime")
    NATIVE = RUNTIME / "native.sock"
    #: The unit's `Environment=HOME=` and `Environment=TILO_RUNTIME_PROFILE=`, which the walk
    #: names by `--profile` instead: a profile named in the environment is a profile named apart,
    #: whose sockets move with it, and the unit's daemon listens where every account finds it.
    PROFILE = Path("/var/lib/tilo/state")
    #: How long the daemon may take to answer.
    START_WITHIN = 120.0
    def __init__(self, state: Path, out: Path, apps: str = "",
                 tapps: list[Path] | tuple = ()):
        self.state = state
        self.out = out
        #: The session's apps and the walk's tilolang packages, which the daemon serves from
        #: its own store.
        self.apps = apps
        self.tapps = list(tapps)
        self.account = real_apps.session_account()
        #: The store the daemon and the session share, and the paths beside it, once the daemon
        #: starts: what the session is told so both install into, and launch from, one store.
        self.store_env: dict = {}
        self.proc: subprocess.Popen | None = None
        self.log = None
        #: Why the machine's daemon, or the login, did not come up, for the walk's report.
        self.trouble: str | None = None
        #: The device's app host's socket, and the hosts it started, one a launch.
        self.app_host: socket.socket | None = None
        self.hosts: list[subprocess.Popen] = []

    def env(self) -> dict:
        """What the session is told so it starts no daemon of its own, and the store both it and
        the daemon install apps into: a device's user store, which the shell and the daemon that
        serves it share, so a style the person installs in their session is one the daemon
        publishes in their workspace without a restart."""
        return {"TILO_SESSION_MACHINE_DAEMON": "1", **OFFLINE, **self.store_env}

    def failure(self) -> str | None:
        return self.trouble

    def start(self) -> dict:
        """Start the machine's daemon and wait for its native endpoint."""
        if self.account is None:
            return {}
        try:
            self._launch()
        except BaseException as error:
            self.trouble = str(error)
            print(f"==> the machine's device daemon did not start: {error}", file=sys.stderr)
            raise
        return self.env()

    def _launch(self) -> None:
        # The unit's `RuntimeDirectory` and its state: the one open to every account, the other
        # private to the account the daemon runs as, which the daemon refuses to serve otherwise.
        self.RUNTIME.mkdir(parents=True, exist_ok=True)
        # Each version walks a computer of its own, with its own identity root: the daemon starts
        # from no state of the last one's. A record that this account already founded a person,
        # whose identity lives in the last version's root, would answer its sign-in with that
        # person and never a shell, since their part cannot start without their identity.
        if self.PROFILE.exists():
            shutil.rmtree(self.PROFILE)
        # Made by root, the account the daemon runs as: a daemon is the computer's only when it
        # runs as root or `tilo` and that same account owns the computer's profile, and it refuses
        # the profile otherwise.
        self.PROFILE.mkdir(parents=True, exist_ok=True)
        os.chown(self.PROFILE, 0, 0)
        self.PROFILE.chmod(0o700)
        # This machine's own app catalogue, as the daemon reads it for the workspaces founded
        # here (its profile's `registries.toml`, `tilo-runtime`'s `FOUNDING_REGISTRIES`): the
        # apps it runs are the builds in its own store, and the official store is named and
        # disabled, as a development session's own daemon names it. A workspace founded here
        # then records a store that offers nothing, so no session or daemon of this offline
        # machine asks the store anything. It is written after the profile is cleared above,
        # which takes everything in it, and before the daemon reads it.
        catalogue = self.PROFILE / "registries.toml"
        catalogue.write_text(
            "[[registry]]\n"
            'name = "Tilo main"\n'
            'base_url = "https://apps.tilo.so"\n'
            f'owner_pubkey_hex = "{official_registry_owner()}"\n'
            "enabled = false\n")
        catalogue.chmod(0o644)
        logs = self.out / "logs"
        logs.mkdir(parents=True, exist_ok=True)
        # The device's image, made empty before the daemon starts and filled after it: the daemon
        # binds its own endpoint from its profile and its identity, and reads the store only when
        # an app asks. Installing and copying the person's apps is the walk's heaviest I/O, and
        # waiting for the daemon behind it made a daemon a slow machine kept from its endpoint.
        system, publishers, user = self._image_paths()
        env = {**OFFLINE, **os.environ,
               # The unit's own environment, over the walk's identity root.
               "HOME": str(self.PROFILE),
               "TILO_IDENTITY_ROOT": str(self.state / "identity"),
               # The store the session installs into and launches from, as a device's user store,
               # the system store every account reads (/usr/share/tilo-apps on a device), and the
               # publishers the image trusts.
               "TILO_APPS_DATA_DIR": str(user),
               "TILO_APPS_SYSTEM_DIR": str(system),
               "TILO_RUNTIME_BUNDLE_DIR": str(user / "runtimes"),
               "TILO_LAUNCHER_TRUSTED_PUBLISHERS_FILE": str(publishers),
               # The device's data home: the one compiled store its installs fill and the
               # processes it starts read, as a real device's daemon keeps.
               "XDG_DATA_HOME": str(user.parent / "data"),
               "XDG_RUNTIME_DIR": str(self.RUNTIME),
               "RUST_LOG": os.environ.get("RUST_LOG", DAEMON_LOG)}
        # What the session is told to read and write the store by, as a device's login is: the
        # one store the shell installs into is the one the daemon publishes from.
        self.store_env = {
            "TILO_APPS_DATA_DIR": str(user),
            "TILO_APPS_SYSTEM_DIR": str(system),
            "TILO_RUNTIME_BUNDLE_DIR": str(user / "runtimes"),
            "TILO_LAUNCHER_TRUSTED_PUBLISHERS_FILE": str(publishers),
        }
        self.log = (logs / "machine-daemon.log").open("w")
        self._host_apps(logs)
        self.proc = subprocess.Popen([str(BUILD / "bin/tilo-runtime"),
                                      "--profile", str(self.PROFILE)],
                                     stdout=self.log, stderr=subprocess.STDOUT,
                                     env=env, start_new_session=True,
                                     # What the daemon writes in the person's store (the
                                     # registry above all) is root's, and every account reads
                                     # it, as it reads a package's files: the session replaces
                                     # it by renaming over it in its own directory.
                                     umask=0o022)
        # What the session's login needs is the store, not the daemon's endpoint: the apps are
        # installed and the image filled while the daemon binds. A store that cannot be made ends
        # the daemon with it, rather than leaving it serving nothing.
        try:
            self._own_store(system, publishers, user)
        except BaseException:
            self.stop()
            raise
        until("the machine's device daemon",
              lambda: self.NATIVE.exists()
              or (self.proc.poll() is not None and self._died()), self.START_WITHIN, 0.1)

    #: The device's app host (`tilo-app-host.socket`, `tilo-app-host@.service`), which systemd
    #: serves on a device: the daemon, which runs as the device's account, has every app it starts
    #: with no person's session (a held connection, an origin connector) started there, as the
    #: account `tilo-app` (seat.sh makes it), never as its own.
    APP_HOST = Path("/run/tilo-app-host.sock")
    APP_HOST_RUNTIME = Path("/run/tilo-app-host")
    APP_ACCOUNT = "tilo-app"

    def _host_apps(self, logs: Path) -> None:
        """Serve the app host's socket as its units do on a device, which the walk's VM runs no
        systemd for: one `tilo-launcher host` a connection, as `tilo-app`, the connection its
        standard input, in a runtime directory of its own (`RuntimeDirectory=`)."""
        import pwd
        account = pwd.getpwnam(self.APP_ACCOUNT)
        self.APP_HOST.unlink(missing_ok=True)
        listener = socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET)
        listener.bind(str(self.APP_HOST))
        # `SocketUser=tilo`, `SocketMode=0600`: only the daemon's account connects. The walk's
        # daemon is root's.
        self.APP_HOST.chmod(0o600)
        listener.listen(16)
        self.APP_HOST_RUNTIME.mkdir(mode=0o755, exist_ok=True)
        log = (logs / "app-host.log").open("a")
        launcher = BUILD / "bin/tilo-launcher"

        def serve() -> None:
            for launch in itertools.count(1):
                try:
                    link, _ = listener.accept()
                except OSError:
                    return
                runtime = self.APP_HOST_RUNTIME / str(launch)
                runtime.mkdir(mode=0o700)
                os.chown(runtime, account.pw_uid, account.pw_gid)
                with link:
                    self.hosts.append(subprocess.Popen(
                        [str(launcher), "host"], stdin=link.fileno(), stdout=log, stderr=log,
                        env={"HOME": account.pw_dir, "PATH": os.environ.get("PATH", ""),
                             "RUNTIME_DIRECTORY": str(runtime)},
                        user=account.pw_uid, group=account.pw_gid, extra_groups=[],
                        umask=0o077, start_new_session=True))

        threading.Thread(target=serve, name="app-host", daemon=True).start()
        self.app_host = listener

    #: Where the daemon keeps what a device's image ships beside it: the user and system stores
    #: (the image's /usr/share/tilo-apps) and the publishers it trusts, outside its profile, which
    #: each start begins anew.
    IMAGE = Path("/var/lib/tilo/walk-image")

    def _image_paths(self) -> tuple[Path, Path, Path]:
        """Where the device's image keeps its stores, made empty: the system store, the
        publishers file and the user store, in the paths the daemon is started over and
        [`Self::_own_store`] fills. The daemon binds its endpoint without reading them, so the
        image may be empty while it starts and be filled under the session's login."""
        if self.IMAGE.exists():
            shutil.rmtree(self.IMAGE)
        user, system, data = self.IMAGE / "user", self.IMAGE / "system", self.IMAGE / "data"
        publishers = self.IMAGE / "keys/runtime-publishers.txt"
        self.IMAGE.mkdir(parents=True, exist_ok=True)
        publishers.parent.mkdir(parents=True, exist_ok=True)
        user.mkdir(parents=True, exist_ok=True)
        system.mkdir(parents=True, exist_ok=True)
        # The device's data home, which its daemon compiles apps' modules into: the installs
        # and the daemon read the one compiled store there, as a real device's do.
        data.mkdir(parents=True, exist_ok=True)
        publishers.touch()
        return system, publishers, user

    def _data_home(self) -> Path:
        """The device's data home: where its daemon keeps the modules its installs compiled."""
        return self.IMAGE / "data"

    def _own_store(self, system: Path, publishers: Path, user: Path) -> None:
        """Put what the session prepared into the device's stores, as a device's image and the
        daemon's own installs put them: the installed apps and runtimes in the user store both
        the session and the daemon write, the system store and the trusted publishers where every
        account reads them. The session prepared them in the person's state, which is the
        person's alone (0700); a device's login and daemon share the user store, so what the
        session installs is what the daemon publishes (`$TILO_APPS_DATA_DIR`). The store's
        directories are the person's, and the daemon runs with the umask that leaves what it
        writes there readable to them."""
        # Everything the session will run installed first, as its own start installs it, so the
        # copy below holds every app the person has, not only those an earlier step prepared.
        argv = [str(real_apps.SESSION), "--no-build", "--prepare-only", "--headless",
                "--apps", self.apps, "--state", str(self.state)]
        for tapp in self.tapps:
            argv += ["--install-tapp", str(tapp)]
        for key in prebuilt_publishers():
            argv += ["--app-publisher", key]
        # The installs compile into the device's data home, the one its daemon reads them from:
        # one compiled store, as a real device's installs and daemon share.
        run(argv, cwd=real_apps.REPO, env={**os.environ, "XDG_DATA_HOME": str(self._data_home())})
        for source, target in ((self.state / "apps", user),
                               (self.state / "system", system)):
            if source.is_dir():
                # The empty directory the daemon was started over: the copy replaces it whole.
                shutil.rmtree(target, ignore_errors=True)
                shutil.copytree(source, target, symlinks=True)
            else:
                target.mkdir(parents=True, exist_ok=True)
        if (self.state / "keys/runtime-publishers.txt").is_file():
            shutil.copyfile(self.state / "keys/runtime-publishers.txt", publishers)
        # The person's store is the person's: the session installs there, and the store chmods
        # what it makes. Every account reads the system store and the publishers file, as every
        # account reads /usr/share/tilo-apps and /etc/tilo on a device, and what the image ships
        # stays the image's: root's, written by no one. The app host's account (`tilo-app`) is in
        # no group of the person's, and a launch it starts reads the publishers file before it
        # trusts any runtime. The daemon runs as root and reads or writes the person's store
        # beside them.
        owner = self.account.pw_uid if self.account is not None else os.getuid()
        group = self.account.pw_gid if self.account is not None else os.getgid()
        for path in [self.IMAGE, *self.IMAGE.rglob("*")]:
            within_user = path == user or user in path.parents
            os.chown(path, owner if within_user else 0, group, follow_symlinks=False)
            if path.is_symlink():
                continue
            # Both stores are the device's: the person's user store and the system store every
            # account reads, as /usr is in a device's image. The app host starts an app with no
            # person's session as an account of its own, and verifies the package it runs
            # against both, so neither may be the owner's alone to read. Each is its owner's to
            # write, as on a device: the person's session installs apps and its runtime into the
            # user store, and the system store is the image's alone.
            if path.is_dir():
                path.chmod(0o755)
            else:
                # A program the store keeps, a runtime's own included, stays one: the launcher
                # runs it from the store.
                runs = path.stat().st_mode & 0o111
                if within_user:
                    path.chmod(0o755 if runs else 0o644)
                else:
                    path.chmod(0o555 if runs else 0o444)
        # A device's computer store is readable by the accounts that run its apps: the app host
        # starts an app with no person's session as an account of its own, and reads the package
        # it runs — its payload, its signed record, the publishers it trusts — from here. The
        # store's own directories stay the person's; this is where every account enters it.
        self.IMAGE.chmod(0o755)
        with contextlib.suppress(OSError):
            parent = self.IMAGE.parent
            parent.chmod(parent.stat().st_mode | 0o055)

    def _died(self):
        said = self.log_path().read_text(errors="replace") if self.log_path().is_file() else ""
        raise Failed(f"the machine's device daemon ended ({self.proc.returncode}): {said[-1600:]}")

    def log_path(self) -> Path:
        return self.out / "logs" / "machine-daemon.log"

    def _account_env(self) -> dict:
        """The environment the session script gives a command of the person's: its own state
        tree, its identity, and the seat's runtime directory."""
        return {
            "HOME": str(self.state / "home"),
            "XDG_CONFIG_HOME": str(self.state / "config"),
            "XDG_DATA_HOME": str(self.state / "data"),
            "XDG_STATE_HOME": str(self.state / "state"),
            "XDG_CACHE_HOME": str(self.state / "cache"),
            "XDG_RUNTIME_DIR": (os.environ.get("TILO_SESSION_RUNTIME")
                                or f"/run/user/{self.account.pw_uid}"),
            "TMPDIR": str(self.state / "tmp"),
            "TILO_IDENTITY_ROOT": str(self.state / "identity"),
        }

    def _signed_in(self, uid: int) -> tuple[dict, int | None]:
        """Say the account `uid` signed in, as `pam_tilo` does, and answer what the daemon said
        of the person and the descriptor the answer carried."""
        person, fd = daemon_ask(self.NATIVE, "seats#signed-in", {"uid": uid})
        if not person:
            raise Failed("the machine's daemon answered no person for the sign-in")
        return person, fd

    def login(self, _session_env: dict) -> tuple[dict, dict]:
        """The login: seat the session's account and take the connection its sign-in answers
        with, which the session claims its link on. Answered as the environment the session gains
        and the descriptors handed on.

        An account with no person yet is answered a founding link: the session claims it and
        founds its person itself at startup, as a session a sign-in started does, since the daemon
        admits the founding call only from the process that claimed it."""
        if self.account is None:
            return {}, {}
        said, fd = self._signed_in(self.account.pw_uid)
        if said.get("shell") is not True or fd is None:
            raise Failed(f"the machine's daemon answered no link for the person's shell: "
                         f"{json.dumps(said)}")
        return {"TILO_SHELL_LINK_FD": str(fd)}, {"TILO_SHELL_LINK_FD": fd}

    def threads(self) -> str:
        """Where each of the daemon's threads waits now: from `/proc` (its scheduler state, wait
        channel, system call and kernel stack), which answers even when the daemon answers
        nothing, then the daemon's own report of their stacks from its liveness socket. A walk
        whose session stopped answering because the daemon did reads here why the daemon did."""
        proc = self.proc
        if proc is None or proc.poll() is not None:
            return "the daemon is not running\n"
        lines = []
        tasks = Path(f"/proc/{proc.pid}/task")
        for task in sorted(tasks.iterdir(), key=lambda path: int(path.name)):
            def read(name: str, task: Path = task) -> str:
                try:
                    return (task / name).read_text(errors="replace").strip()
                except OSError as error:
                    return f"({error.strerror})"
            state = read("stat").rpartition(")")[2].split()[:1]
            lines.append(f"{task.name} {read('comm')} state={''.join(state)} "
                         f"wchan={read('wchan')} syscall={read('syscall')}")
            stack = read("stack")
            if stack:
                lines.extend(f"    {frame}" for frame in stack.splitlines())
        lines.append("")
        live = Path(f"{self.NATIVE}.live")
        try:
            with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as s:
                s.settimeout(30)
                s.connect(str(live))
                s.sendall(b'{"op":"threads"}\n')
                buf = b""
                while b"\n" not in buf:
                    chunk = s.recv(1 << 20)
                    if not chunk:
                        break
                    buf += chunk
            answer = json.loads(buf.partition(b"\n")[0] or b"null")
            for thread in (answer or {}).get("threads", []):
                lines.append(f"thread {thread.get('tid')} {thread.get('name')} "
                             f"state={thread.get('state')} wait={thread.get('wait')}")
                lines.append(str(thread.get("backtrace", "")))
            if not (answer or {}).get("threads"):
                lines.append(f"the daemon's liveness answered {answer!r}")
        except (OSError, ValueError) as error:
            lines.append(f"the daemon's liveness at {live} did not answer: {error}")
        return "\n".join(lines) + "\n"

    def stop(self) -> None:
        if self.account is None:
            return
        proc = self.proc
        if proc is not None and proc.poll() is None:
            with contextlib.suppress(ProcessLookupError):
                os.killpg(proc.pid, signal.SIGTERM)
            try:
                proc.wait(30)
            except subprocess.TimeoutExpired:
                with contextlib.suppress(ProcessLookupError):
                    os.killpg(proc.pid, signal.SIGKILL)
                proc.wait(10)
        self.proc = None
        # Each host ends with the daemon's side of its connection; one that did not is ended
        # with what it ran (`KillMode=control-group`).
        if self.app_host is not None:
            self.app_host.close()
            self.app_host = None
        for host in self.hosts:
            with contextlib.suppress(ProcessLookupError):
                os.killpg(host.pid, signal.SIGKILL)
            host.wait()
        self.hosts.clear()
        if self.log is not None:
            self.log.close()
            self.log = None


def start_signed_in(session: Session, state: Path, out: Path, *, apps: str, tapps: list[Path],
                    tag: str, env: dict, session_args: list[str] | None = None,
                    then: Callable[[], None] | None = None) -> tuple["MachineFiles",
                                                                      "MachineDaemon"]:
    """Start `session` on `state` as a device's login starts it: the machine's device daemon and
    files daemon beside it, the person signed in through the daemon before the desktop starts,
    as Tilo OS signs a person in. `then` runs once the desktop is up, still under the same
    cleanup (a walk's further devices). A start that fails stops all three.

    A session started any other way has no person signed in to the machine, and the machine's
    daemon offers it none of the person's apps."""
    machine = MachineFiles(state, out)
    daemon = MachineDaemon(state, out, apps, tapps)
    env = {**env, **daemon.start()}
    trouble = lambda: machine.failure() or daemon.failure()  # noqa: E731

    # The person signs in before the machine's files daemon asks the device anything: what it
    # serves is the person's, and a daemon with no person signed in has none.
    def logged_in():
        added, fds = daemon.login(env)
        return {**machine.start(), **added}, fds
    try:
        session.start(apps=apps, fresh=True, out=out / "logs", tag=tag, tapps=tapps,
                      session_args=session_args, env=env, abort=trouble, prepare=logged_in,
                      app_publishers=prebuilt_publishers())
        through_setup(session)
        if then is not None:
            then()
    except BaseException:
        session.stop()
        machine.stop()
        daemon.stop()
        raise
    return machine, daemon


#: The ways through the setup a first sign-in opens, as a person takes them: the identity is
#: made by then, its backup is left for later (Devices keeps offering it), the media formats are
#: left for another day, and the desktop is entered.
SETUP_WAYS = ["Later", "Not now", "Continue to desktop"]
#: How long a started session may take to show its setup, when it opens one.
SETUP_SHOWS_WITHIN = 20.0


def through_setup(session: Session) -> None:
    """Go through the setup the person's first sign-in opens, as they would, until the desktop is
    theirs. A session that opens no setup goes straight on."""
    # The outgoing page can still be drawn for a frame after the click.
    # Only the following choices can advance setup from here.
    remaining = SETUP_WAYS
    deadline = time.monotonic() + SETUP_SHOWS_WITHIN
    while remaining:
        listed = targets_of(session, remaining)
        way = next((way for way in remaining if named_in(listed, way) is not None), None)
        if way is None:
            if time.monotonic() >= deadline:
                if remaining == SETUP_WAYS:
                    return
                raise Failed(f"setup did not advance to any of {remaining!r}")
            time.sleep(0.25)
            continue
        press(session, way)
        remaining = remaining[remaining.index(way) + 1:]
        deadline = time.monotonic() + SETUP_SHOWS_WITHIN


# --- what the app holds, read back ------------------------------------------------------------

def app_action(session: Session, app: str, operation: str, resource: str | None = None):
    """The action `operation` the window of `app` publishes: found by the name
    the app gives it, never by the words its title reads in. Its application is
    `app` exactly (`so.tilo.notes` never matches `so.tilo.notes`). Only that
    application's rows are listed."""
    for row in session.actions(app=app):
        at = address(row)
        if (row.get("app_id") == app and at is not None and at[1] == operation
                and resource in (None, at[0])):
            return row
    return None


def own_resource(session: Session, app: str) -> str:
    """The app's own root resource (`tl:<app>:root-…`, minted afresh each run): the record its
    window shows, told apart from the records of other apps it draws beside its own — an app
    publishes a read on every record it shows, and its own is the one its root names."""
    prefix = f"tl:{app}:root-"
    for row in session.actions(app=app):
        at = address(row)
        if at and at[0].startswith(prefix) and "/" not in at[0][len(prefix):]:
            return at[0]
    raise Failed(f"{app} names no root resource of its own")


def row_for(rows: list[dict], resource: str, action: str, kind: str | None = None) -> dict | None:
    """The catalogue row offering `resource`'s `action`, whichever provider lists
    it: a workspace's actions are published under the workspace's own provider
    id, which is not the same string on the next run, so a walk names the
    resource and the action and lets the desktop say who lists them. Should two
    providers offer it, the one whose request is answered first wins — the walk
    called it, so what it does is one thing.

    `kind` names a resource of that kind instead: a run mints a shell's own
    record ids (`tl:so.tilo.shell:root-cejnvssb`), so the walk gives the kind
    and the row it stands on is found whichever id the run gave it."""
    for row in rows:
        at = address(row)
        if at is None or at[1] != action:
            continue
        if at[0] == resource or (
                kind is not None and (row.get("resource") or {}).get("kind") == kind):
            return row
    return None


def value_of(answer: dict | str):
    try:
        return answer["Completed"]["output"]["value"]
    except (KeyError, TypeError):
        raise Failed(f"an answer without a value: {json.dumps(answer)[:2000]}") from None


def place_beside(displays: list[dict], other: str) -> tuple[float, float] | None:
    """The canvas point a screen of another device sits at to stand right of `other`'s screens:
    their top, and their rightmost edge. `None` until `other` has screens in the layout."""
    theirs = [display for display in displays if display.get("device") == other]
    if not theirs:
        return None
    top = min(display["rect"][1] for display in theirs)
    right = max(display["rect"][0] + display["rect"][2] for display in theirs)
    return right, top


def read_back(session: Session, app: str) -> dict:
    """The app's own read — the one on the resource its "Show this window" stands
    on — as this person reads it."""
    own = until_value(f"{app}'s 'Show this window'",
                      lambda: app_action(session, app, "activate-window"), 60)
    own = address(own)[0]
    action = until_value(f"{app}'s read on {own}",
                         lambda: app_action(session, app, "read", own), 60)
    return value_of(session.invoke_row(action))


def records_named(app: str, found) -> set[str]:
    """The ids of `app`'s records that `found` names, as a resource (`tl:<app>:<id>`, or
    `tl:<app>` for the app's record of the workspace) or anywhere in a read of it."""
    if isinstance(found, dict):
        return set().union(*(records_named(app, value) for value in found.values()))
    if isinstance(found, list):
        return set().union(*(records_named(app, value) for value in found))
    if not isinstance(found, str):
        return set()
    if found == f"tl:{app}":
        return {""}
    return {found.removeprefix(f"tl:{app}:")} if found.startswith(f"tl:{app}:") else set()


def held_in(read, wanted: list[str]) -> list[str]:
    """The words of `wanted` a read of the app's own record does not hold: what
    the app says it keeps, read as one text, must name each of them. Words that
    are there come back empty, so a step fails on exactly what is missing."""
    text = read if isinstance(read, str) else json.dumps(read, ensure_ascii=False)
    return [word for word in wanted if word not in text]


def notes_held(read: dict) -> int | None:
    """How many notes a read of the app's own record lists, where the read says:
    the records whose kind is a note, or the collection of notes it holds under
    `notes` or `pages`. An app whose own read is of its notebook alone (its
    notes kept in a part beside it) answers None: what it holds is not this."""
    if not isinstance(read, dict):
        return None
    records = read.get("records")
    if isinstance(records, list) and records:
        counted = [r for r in records if isinstance(r, dict)
                   and str(r.get("kind", "")).rsplit(".", 1)[-1] in ("Note", "Page")]
        if counted:
            return len(counted)
    found: list[int] = []

    def walk(value, key: str | None) -> None:
        if isinstance(value, dict):
            items, count = value.get("items"), value.get("count")
            if isinstance(items, list) and (
                    (key or "").lower() in ("notes", "pages")
                    or any(isinstance(item, dict)
                           and str(item.get("type", "")).rsplit(".", 1)[-1] in ("Note", "Page")
                           for item in items)):
                found.append(count if isinstance(count, int) else len(items))
            for inner, inner_value in value.items():
                walk(inner_value, inner)
        elif isinstance(value, list):
            for inner in value:
                walk(inner, key)

    walk(read, None)
    return found[0] if found else None


# --- the versions a walk names -------------------------------------------------------------------

def source_of(spec: dict, variant: str) -> str | None:
    """The tree path whose presence means the version still exists: what the
    version names as its `source`, else its tilolang package's directory, else
    its native app's. A version whose source is gone was retired by the change
    under test and is not walked; the walk compares what replaced it."""
    v = spec[variant]
    if v.get("source"):
        return v["source"]
    if v.get("package"):
        return str(package_dir(v["package"]).relative_to(REPO))
    native = v.get("native") or (spec.get("native") if variant == "rust" else None)
    if native:
        return f"apps/{native.split()[0]}"
    return None


def package_dir(package: str) -> Path:
    """The directory of the tilolang package a walk names: one of the apps a person gets by
    its name under `apps/tl` (`notes`), or any other package by its path in the tree
    (`examples/rust-tally`), as an author names their own wherever it is."""
    return REPO / package if "/" in package else REPO / "apps/tl" / package


# A version's `packages` naming this builds every tilolang app under apps/tl ([`tl_apps`]).
EVERY_TL_APP = "*"

# What the session says of a tilolang window that opened and shows nothing of its app: a spare
# window process that ended before it was bound or could not start, and a window whose instance
# its app's tilolang process was never handed.
UNOPENED = (
    "a spare window ended unbound",
    "no spare window",
    "a tilolang window's instance runs nowhere",
    "a tilolang window's instance was not handed to its process",
    "a tilolang window's instance could not be handed over",
)


def tl_apps() -> list[tuple[str, str]]:
    """Every tilolang app under apps/tl a person can open, as its directory and its id: each
    directory with an `app.tl`, the shell aside (its window shows the shell's settings, which
    `app-walks/shell.json` walks, and the session installs the shell itself)."""
    found = []
    for directory in sorted((REPO / "apps/tl").iterdir()):
        source = directory / "app.tl"
        if not source.is_file():
            continue
        named = re.search(r"^app\s+([a-z0-9.\-]+)", source.read_text(), re.M)
        if named and named.group(1) != "so.tilo.shell":
            found.append((directory.name, named.group(1)))
    return found


def packages_of(spec: dict, variant: str) -> list[str]:
    """The tilolang packages this version's session installs: its own and the ones every
    version needs, each once; `*` names every tilolang app ([`tl_apps`])."""
    v = spec[variant]
    packages = list(v.get("packages") or ([v["package"]] if v.get("package") else []))
    packages += [p for p in spec.get("packages") or [] if p not in packages]
    if EVERY_TL_APP in packages:
        packages = [p for p in packages if p != EVERY_TL_APP]
        packages += [name for name, _ident in tl_apps() if name not in packages]
    return packages


def present(spec: dict, variant: str) -> bool:
    source = source_of(spec, variant)
    return source is None or (REPO / source).exists()


def apps_of(spec: dict, variant: str) -> str:
    """The session build's apps this version's session installs: the ones every
    version of the walk needs (`apps`, such as Files for a launcher walk), and
    this version's own native app."""
    v = spec[variant]
    native = v.get("native") or (spec.get("native", "") if variant == "rust" else "")
    return " ".join(name for name in f"{spec.get('apps', '')} {native}".split())


def live_of(spec: dict, named: list[str]) -> str:
    """The version a person gets today: the step file's `live`, where it is still
    in the tree, else the one version left."""
    live = spec.get("live")
    if live in named:
        return live
    return "tl" if "tl" in named else named[0]


# --- the walk ---------------------------------------------------------------------------------

def pick(value, variant: str):
    """The value a step means in `variant`: a dict naming the versions differs
    per version, anything else is the same for both."""
    if isinstance(value, dict) and set(value) & set(VARIANTS):
        if variant not in value:
            raise Failed(f"the step names no {variant} value: {json.dumps(value)}")
        return value[variant]
    return value


def alternative(value, variant: str):
    """One of several controls a step tries, or None when this one is written
    for a version other than `variant`."""
    if isinstance(value, dict) and set(value) & set(VARIANTS) and variant not in value:
        return None
    return pick(value, variant)


def targets_of(session: Session, selectors=()) -> list[dict]:
    """The controls the session shows, narrowed to those `selectors` name: a name, an identity
    or the start of a name is asked of the session, which returns those controls alone. A
    selector that picks among the controls of one name (`menuitem`) asks for that name's, and
    one that names what an identity does (`doing`) for those identities. No selectors lists
    every control: a step accounts for the whole surface only where it says so."""
    names, identities, prefixes = [], [], []
    doing = None
    whole = False
    for selector in selectors:
        if isinstance(selector, dict):
            if set(selector) == {"prefix"}:
                prefixes.append(selector["prefix"])
            elif set(selector) == {"menuitem"}:
                names.append(selector["menuitem"])
            elif set(selector) == {"key"}:
                identities.append(selector["key"])
            elif set(selector) == {"doing"}:
                doing = selector["doing"]
            else:
                whole = True
        elif ID_SEP in str(selector):
            identities.append(selector)
        else:
            names.append(selector)
    if not selectors or whole:
        return session.targets()
    return session.targets(names=names, identities=identities, prefixes=prefixes, doing=doing)


def named_in(targets: list[dict], selector) -> dict | None:
    """The control `selector` names among `targets`, as `control` names one: an identity, a
    name, the first control whose name starts as `{"prefix": ..}` says, the one an identity
    does (`{"doing": ..}`), or the widest drawn one of a `{"menuitem": ..}` name."""
    if isinstance(selector, dict) and "menuitem" in selector:
        found = [
            target
            for target in targets
            if target.get("name") == selector["menuitem"] and drawn(target)
        ]
        return max(found, key=lambda target: target["rect"][2]) if found else None
    return next((target for target in targets if matches(target, selector)), None)


def control(session: Session, selector) -> dict | None:
    """The control `selector` names: an identity (a record kind and its
    operation), a name the widget answers to, `{"prefix": "note-"}` for the
    first control whose name starts that way (a row the app names by its id),
    `{"doing": "dpj7scfe"}` for the control that edits the field or runs the
    action with that id, on whatever record the window shows it for — the end
    of an identity is stable where the record it stands on is not — or
    `{"menuitem": "Tag…"}` for the widest drawn control of that name: the row a
    menu draws for its command, not a button of the window that says the same
    words. The session is asked for those controls alone, not every one it shows."""
    return named_in(targets_of(session, [selector]), selector)


def matches(target: dict, selector) -> bool:
    """Whether `target` is one `selector` names: the same forms `control` takes,
    minus the menu item's widest-of-a-name choice."""
    identity = target.get("identity") or ""
    if isinstance(selector, dict):
        if "prefix" in selector:
            return str(target.get("name", "")).startswith(selector["prefix"])
        if "key" in selector:
            return identity == selector["key"]
        return ID_SEP in identity and identity.rsplit(ID_SEP, 1)[-1] == selector.get("doing")
    if ID_SEP in str(selector):
        return identity == selector
    return target.get("name") == selector


def provider_addresses(said: str) -> dict:
    """The addresses a fake model provider server prints, by the name each line
    gives them (`OPENAI_API=…` becomes `openai-api`)."""
    found = {}
    for line in said.splitlines():
        name, _, value = line.partition("=")
        if name and value:
            found[name.strip().lower().replace("_", "-")] = value.strip()
    return found


def machine_sample() -> dict:
    """How busy the machine the walk runs on is now: its one-minute load and its cores, and the
    CPU time counters an open's share of stolen time is read from (on a virtual machine, the time
    its host ran something else while this machine had work: the node's own contention, which
    the machine's load does not show)."""
    with open("/proc/stat") as stat:
        times = [int(t) for t in stat.readline().split()[1:9]]
    return {"at": time.time(), "load": os.getloadavg()[0], "cpus": os.cpu_count(),
            "steal": times[7], "total": sum(times)}


def app_work(roots: list[int], store: Path | None) -> tuple[int, int]:
    """What the processes that run the walked app's own code have run and waited for a core, in
    nanoseconds: every one under `roots` whose executable is a `tilolang-process` host (the
    runtime every tilolang app's instance runs in) or stands in the session's app store (a Rust
    app's own program). The session that composites the desktop, the launcher and the daemons are
    the system's, and their work during a step grows with how long the step waited — a starved
    node draws the same repaint more slowly, not more of it — so they are not the app's.
    """
    parent: dict[int, int] = {}
    exe: dict[int, str] = {}
    for entry in os.listdir("/proc"):
        if not entry.isdigit():
            continue
        try:
            with open(f"/proc/{entry}/stat") as stat:
                after = stat.read().rsplit(")", 1)[-1].split()
            parent[int(entry)] = int(after[1])
        except OSError:
            continue
        try:
            exe[int(entry)] = os.readlink(f"/proc/{entry}/exe")
        except OSError:
            continue
    children: dict[int, list[int]] = {}
    for pid, ppid in parent.items():
        children.setdefault(ppid, []).append(pid)
    store_prefix = f"{store}/" if store is not None else None
    ran = waited = 0
    todo = list(roots)
    seen: set[int] = set()
    while todo:
        pid = todo.pop()
        if pid in seen:
            continue
        seen.add(pid)
        todo.extend(children.get(pid, ()))
        where = exe.get(pid, "")
        if not (where.endswith("/tilolang-process")
                or (store_prefix is not None and where.startswith(store_prefix))):
            continue
        try:
            tasks = os.listdir(f"/proc/{pid}/task")
        except OSError:
            continue
        for task in tasks:
            try:
                with open(f"/proc/{pid}/task/{task}/schedstat") as stat:
                    fields = stat.read().split()
            except OSError:
                continue
            ran += int(fields[0])
            waited += int(fields[1])
    return ran, waited


def app_roots(session, daemon) -> list[int]:
    """The processes whose trees a step's app work is read from: the session the walk started
    (or the one it attached to, which its ready file names) and the machine's device daemon,
    under which an app the walk restarts runs. A stand-in that names neither keeps the wall
    clock alone."""
    roots = []
    proc = getattr(session, "proc", None)
    if proc is not None:
        roots.append(proc.pid)
    elif getattr(session, "work_root", None) is not None:
        roots.append(session.work_root)
    daemon_proc = getattr(daemon, "proc", None)
    if daemon_proc is not None:
        roots.append(daemon_proc.pid)
    return roots


def machine_during(samples: list[dict], at: float) -> dict:
    """The machine beside an open at `at`: its load and cores at the ask before it, and the share
    of its CPU time its host took from that ask to the next sample."""
    before = [s for s in samples if s["at"] <= at + 0.05]
    if not before:
        return {}
    start = before[-1]
    after = next((s for s in samples if s["at"] > start["at"]), None)
    found = {"load": round(start["load"], 1), "cpus": start["cpus"]}
    if after is not None and after["total"] > start["total"]:
        found["steal_pct"] = round(100 * (after["steal"] - start["steal"])
                                   / (after["total"] - start["total"]), 1)
    return found


def session_env(state: Path) -> dict:
    """What a walk's session is told about the stand-ins beside it: where the
    wireless display broker listens, so the display sheet finds the walk's
    stand-in rather than a service this machine does not run; and where the
    person's app secrets are kept, so an app's engine that holds a key (the App
    Publisher's, a mail account's) reaches the walk's file-backed store instead
    of asking a keyring no walk runs."""
    return {**OFFLINE,
            "TILO_PROJECTOR_RUNTIME_DIR": str(state / "projector"),
            "TILO_SECRETS_DIR": str(state / "secrets"),
            # Each open's timings, which the walk holds to the open bar (`Walk.opens`).
            "RUST_LOG": f"{os.environ.get('RUST_LOG') or 'warn'},tilo::launch_latency=info"}


def resolved(served: dict, value):
    """`value` with every `{"served": "name.path"}` in it replaced by what the
    run answered under `name`: a provider's id, a stand-in's address, which no
    step file can know before the run makes them."""
    if isinstance(value, dict) and "served" in value:
        at = served
        for key in str(value["served"]).split("."):
            at = at.get(key) if isinstance(at, dict) else None
        if at is None:
            raise Failed(f"nothing the run served is called {value['served']!r}")
        return at
    if isinstance(value, dict):
        return {key: resolved(served, inner) for key, inner in value.items()}
    if isinstance(value, list):
        return [resolved(served, inner) for inner in value]
    return value


def part_to_press(selector, target: dict) -> tuple[float, float, float, float]:
    """Where a press on `target` lands: the part of it a person sees, as `drawn` reads it."""
    part = target["shown"] if "shown" in target else target.get("rect")
    if part is None:
        raise Failed(f"the control {selector!r} shows nothing to press")
    return (float(part[0]), float(part[1]), float(part[2]), float(part[3]))


def drawn(target: dict) -> bool:
    """Whether `target` is drawn anywhere: a control a window holds open but does
    not show — a menu's items while its menu is closed — stands nowhere, and a
    press aimed at it lands on nothing; one a scroll holds past its edge stays
    listed, standing nowhere until the walk scrolls to it."""
    shown = target["shown"] if "shown" in target else target.get("rect")
    return shown is not None and shown[2] > 0 and shown[3] > 0 and shown[0] >= 0 and shown[1] >= 0


#: The app the shell's own chrome belongs to. A window's tab in the strip
#: (`…\x1ftab:<key>\x1freorder_place`), its bar (`…\x1f<window>\x1fbring_forward`), the dock
#: and the shell's menus are all actions of this app, so each carries its identity. What an
#: app draws in its window is identified by that app's id, or by no identity at all.
SHELL_APP = "so.tilo.shell"
#: The identity part a window's tab carries: the tab is named after the record its window
#: shows, so the record's name stands there as the window's title, never as the app's content.
WINDOW_TAB = ID_SEP + "tab:"


def is_chrome(target: dict) -> bool:
    """Whether `target` is the system's chrome — a window's tab or bar, the dock, a shell
    menu — rather than what an app draws in its window."""
    identity = target.get("identity") or ""
    return identity.startswith(f"tl:{SHELL_APP}:") or WINDOW_TAB in identity


def counted_targets(targets: list[dict], selector, include: str = "content") -> list[dict]:
    """The targets `selector` names that a count reads. What an app shows in its window is the
    count by default: the system's chrome is left out, since a window's tab and bar are named
    after the record the window shows and would count that name a second or third time. A step
    that means to count the chrome too says `"include": "chrome"`."""
    return [target for target in targets
            if matches(target, selector)
            and (include == "chrome" or not is_chrome(target))]


def count_include(value: dict) -> str:
    """What a count reads: the app's content alone (the default), or the system's chrome too,
    which a step says with `"include": "chrome"`. A count that says neither is a step file's
    mistake, refused plainly rather than read as one of them."""
    include = value.get("include", "content")
    if include not in ("content", "chrome"):
        raise Failed(f"a count includes \"content\" or \"chrome\", not {include!r}")
    return include


def intersection(*rects):
    """The visible part in desktop coordinates. A hidden control has no intersection."""
    if any(not rect or len(rect) != 4 or any(type(v) not in (int, float)
                                             or not math.isfinite(v) for v in rect)
           for rect in rects):
        return None
    x, y = max(r[0] for r in rects), max(r[1] for r in rects)
    w, h = min(r[0] + r[2] for r in rects) - x, min(r[1] + r[3] for r in rects) - y
    return (x, y, w, h) if w > 0 and h > 0 else None


def into_view(session: Session, selector, window: dict | None, target: dict, *, refresh=None) -> dict:
    """The pointer, rect and shown all use desktop coordinates. After a wheel turn,
    wait for the owning surface and read the row anew before returning any point."""
    def reread():
        windows = [w for w in session.windows(window["app_id"])
                   if w.get("window") == window["window"] and w.get("tab") == window.get("tab")]
        if len(windows) != 1 or (window.get("active") and not windows[0].get("active")):
            raise Failed("the window changed while scrolling")
        matches_here = [t for t in targets_of(session, [selector]) if matches(t, selector)
                        and t.get("identity") == target.get("identity")
                        and t.get("name") == target.get("name")]
        if len(matches_here) != 1:
            raise Failed(f"lost the unique control {selector!r} while scrolling")
        return windows[0], matches_here[0]

    for turn in range(11):
        area = window_area(window)
        if not area or (refresh is None and drawn(target)
                        and (is_chrome(target) or window.get("active") is False)):
            return target
        rect = target["rect"]
        visible = intersection(area, rect, target.get("shown", rect))
        if visible:
            return dict(target, shown=list(visible))
        if turn == 10 or not window.get("window") or not window.get("app_id"):
            break
        left, top, width, height = area
        x, y, w, h = rect
        if x + w <= left or x >= left + width:
            break
        before = window.get("frames")
        if type(before) is not int:
            raise Failed("cannot track the scrolling window's frames")
        displayed = session.presented_frames()
        middle = (max(left, x) + min(left + width, x + w)) / 2
        below = y + h / 2 > top + height / 2
        reply = session.control({"op": "scroll", "x": middle, "y": top + height / 2,
                                 "dy": -240.0 if below else 240.0})
        if reply != {"ok": {}}:
            raise Failed("scroll was not acknowledged")
        sample = refresh or reread
        previous = None

        def stopped():
            nonlocal window, target, previous
            window, target = sample()
            if window.get("frames", 0) <= before or session.presented_frames() <= displayed:
                return False
            # A wheel can animate several frames. Compare fresh readings across polls.
            current = (tuple(window_area(window)), tuple(target["rect"]),
                       tuple(target.get("shown") or ()))
            stable = current == previous
            previous = current
            return stable

        until_value(f"{selector!r} to settle after scrolling", stopped, TURN_END_WITHIN, 0.05)
    raise Failed(f"the control {selector!r} is outside its window")


def client_targets(session, window):
    """The drawn controls of this client alone. A session without a bound listing cannot press."""
    def valid(t):
        return (isinstance(t, dict) and isinstance(t.get("name"), str)
                and isinstance(t.get("role"), str) and t["role"]
                and isinstance(t.get("actions"), list)
                and all(a in ("activate", "show-context-menu") for a in t["actions"])
                and t.get("pressable") is bool(t["actions"])
                and "shown" in t and (t["shown"] is None or
                    (isinstance(t["shown"], list) and intersection(t["shown"]))))

    client = {"window": window["window"], "tab": window["tab"], "app_id": window["app_id"],
              "workspace": window["workspace_id"], "geometry": window["surface"]["geometry"]}
    reply = session.control({"op": "list_targets", "client": client})
    if (not isinstance(reply, dict) or set(reply) != {"stamp", "targets"}
            or not isinstance(reply["stamp"], str) or not re.fullmatch("[0-9a-f]{64}", reply["stamp"])
            or not isinstance(reply["targets"], list)
            or not all(valid(t) for t in reply["targets"])):
        raise Failed("no bound client controls for the focused window")
    return reply["targets"], {"client": client, "stamp": reply["stamp"]}


def clear_client_point(window, offered, point, target, listing=None, *, context_menu=False):
    """Only the compositor can tell whether a shell surface would take this point.
    Inside the client, refuse every competing press, including unlabelled controls."""
    cx, cy = point
    needed = "show-context-menu" if context_menu else "activate"
    part = intersection(target.get("rect"), target.get("shown"), window["surface"]["geometry"])
    if (needed not in target["actions"] or not part or not
            (part[0] <= cx < part[0] + part[2] and part[1] <= cy < part[1] + part[3])):
        raise Failed(f"the client offers no {needed} at {point}")
    chosen = None
    for index, other in enumerate(offered):
        if other is target:
            chosen = index
            continue
        if other is listing or not other["pressable"] or other["shown"] is None:
            continue
        x, y, w, h = other["shown"]
        if x <= cx < x + w and y <= cy < y + h:
            # No labels, document keys or user content in a refusal.
            raise Failed(f"client control #{index} at {(x, y, w, h)} covers {point} of {part} "
                         f"in window {window['window']} tab {window['tab']} frame {window.get('frames')}")
    if chosen is None:
        raise Failed("no matching drawn client control")
    return chosen


def click_client(session, guard, point, *, context_menu=False):
    """One physical press, only if the same client frame would receive the pointer."""
    request = {"op": "click_window_at", **guard, "x": point[0], "y": point[1],
               "button": "right" if context_menu else "left"}
    try:
        return session.control(request)
    except Refused as error:
        if context_menu:
            raise Failed(f"client refused the context press ({error.code})") from None
        client = guard["client"]
        raise Failed(f"window {client['window']} tab {client['tab']} control #{guard['target']} "
                     f"at {point} in {client['geometry']} "
                     f"refused the press ({error.code})") from None


def press_live_row(session, window_of, name, identity, list_identity, verify, context_menu=False):
    """Press once after the exact list, row and owning surface agree across samples.
    The caller checks the model path and action again before the final hit test."""
    owner = None

    def current_window():
        nonlocal owner
        window = window_of()
        instance = (window.get("app_id"), window.get("window"), window.get("tab"),
                    window.get("workspace_id"))
        if not all(instance) or window.get("active") is not True or owner not in (None, instance):
            raise Failed("the list window changed or lost focus")
        owner = instance
        surface = window.get("surface") or {}
        if (not intersection(surface.get("geometry")) or surface.get("mapped") is not True
                or surface.get("covered_by") or surface.get("clip") is not None):
            raise Failed("the list window is not visible")
        return window

    def sample(phase="scroll"):
        window = current_window()
        area = window["surface"]["geometry"]
        offered, guard = client_targets(session, window)
        rows = [t for t in offered if t.get("name") == name and t.get("identity") == identity]
        lists = [t for t in offered if t.get("identity") == list_identity and drawn(t)]
        if len(rows) != 1 or len(lists) != 1 or rows[0].get("pressable") is not True:
            # The same sample explains the refusal without naming the entry.
            shown_rows = [t for t in rows if drawn(t)]
            matching_lists = sum(t.get("identity") == list_identity for t in offered)
            raise Failed(
                f"expected one enabled row (phase={phase}, rows={len(rows)}, "
                f"drawn_rows={len(shown_rows)}, pressable_drawn_rows={sum(t['pressable'] for t in shown_rows)}, "
                f"lists={matching_lists}, drawn_lists={len(lists)}, "
                f"pressable_drawn_lists={sum(t['pressable'] for t in lists)})"
            )
        row, listing = rows[0], lists[0]
        if not intersection(row.get("rect")) or not intersection(listing.get("shown")):
            raise Failed("missing row or list bounds")
        part = intersection(area, listing["shown"], row["rect"], row.get("shown"))
        if part:
            x, y, w, h = part
            cx, cy = x + w / 2, y + h / 2
            guard["target"] = clear_client_point(window, offered, (cx, cy), row, listing,
                                                 context_menu=context_menu)
        latest = current_window()
        if latest["surface"]["geometry"] != area:
            raise Failed("window changed during the row lookup")
        return latest, dict(row, shown=part, list_area=listing["shown"], guard=guard)

    def bounds(window, row):
        surface = window["surface"]
        if (not row["shown"] or (surface.get("buffer") or {}).get("size") != surface["geometry"][2:]
                or surface.get("effect") != {"offset": [0, 0], "scale": 1, "opacity": 1}):
            return None
        return (window["window"], window["tab"], tuple(window["rect"]), tuple(surface["geometry"]),
                tuple(row["list_area"]), tuple(row["rect"]), row["shown"], row["guard"]["stamp"])

    scrolled = False
    previous = None

    def ready():
        nonlocal scrolled, previous
        try:
            window, row = sample("initial" if previous is None else "stabilizing")
        except Refused as error:
            # The shell can be placing the client again as a menu closes. Only the
            # initial observations may wait for placement. A final check or press is final.
            if error.code != "client_not_at_origin":
                raise
            previous = None
            return None
        if not row["shown"]:
            previous = None
            scrolled = True
            into_view(session, name, window, row, refresh=sample)
            return None
        before = bounds(window, row)
        if not before:
            previous = None
            return None
        stable = before == previous
        previous = before
        return before if stable else None

    anchor = until_shown(f"stable bounds for {name}", ready, 10)
    verify()
    window, row = sample("final")
    final = bounds(window, row)
    if final != anchor:
        if final is None:
            raise Failed("row visibility or surface readiness lost before the press")
        fields = ("window", "tab", "window bounds", "surface bounds", "list bounds",
                  "row bounds", "visible row", "client stamp")
        changed = [field for field, a, b in zip(fields, anchor, final, strict=True) if a != b]
        raise Failed(f"row press withheld before dispatch, changed {', '.join(changed)}")
    x, y, w, h = anchor[6]
    point = (x + w / 2, y + h / 2)
    pressed_at = time.time()
    reply = click_client(session, row["guard"], point, context_menu=context_menu)
    if reply != {"ok": {}}:
        raise Failed("row press was not acknowledged")
    return {"path": name, "identity": identity, "window": anchor[0], "tab": anchor[1],
            "area": anchor[3], "list": anchor[4], "rect": anchor[5], "shown": anchor[6],
            "point": point, "scrolled": scrolled, "frame": window.get("frames"),
            "pressed_at": pressed_at}


def png_rows(path: Path) -> tuple[int, int, int, list[bytes]]:
    """A screenshot's pixels: `(width, height, channels, rows)` of an 8-bit RGB or RGBA PNG, read
    with the standard library alone, as the session writes its snapshots."""
    import struct
    import zlib
    data = path.read_bytes()
    pos, idat, head = 8, [], None
    while pos < len(data):
        length, kind = struct.unpack(">I4s", data[pos:pos + 8])
        body = data[pos + 8:pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            head = struct.unpack(">IIBBBBB", body)
        elif kind == b"IDAT":
            idat.append(body)
    if head is None or head[2] != 8 or head[3] not in (2, 6) or head[6] != 0:
        raise Failed(f"{path} is no 8-bit RGB(A) PNG the walk reads: {head}")
    width, height, channels = head[0], head[1], 4 if head[3] == 6 else 3
    raw = zlib.decompress(b"".join(idat))
    stride = width * channels
    rows: list[bytes] = []
    prev, at = bytearray(stride), 0
    for _ in range(height):
        kind = raw[at]
        line = bytearray(raw[at + 1:at + 1 + stride])
        at += 1 + stride
        for i in range(stride):
            a = line[i - channels] if i >= channels else 0
            b = prev[i]
            c = prev[i - channels] if i >= channels else 0
            if kind == 1:
                line[i] = (line[i] + a) & 255
            elif kind == 2:
                line[i] = (line[i] + b) & 255
            elif kind == 3:
                line[i] = (line[i] + ((a + b) >> 1)) & 255
            elif kind == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                line[i] = (line[i] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        rows.append(bytes(line))
        prev = line
    return width, height, channels, rows


#: The share of a window's pixels under its bar, in percent, that must differ from its most common
#: colour: below it, the window's place shows one flat colour, the shell's background where the
#: app's surface is not drawn. Pages of real apps measure 19% and more; an undrawn window measures
#: half a percent, the shell's own controls behind it.
WINDOW_DRAWN_PERCENT = 2.0


def window_pixels(path: Path, rect: list) -> dict | None:
    """What the window at `rect` in the screenshot at `path` shows under its bar: how much of it,
    in percent, is drawn on its most common colour (`drawn_percent`), whether that colour is a
    dark one (`ground_dark`), and whether the band the app's own header stands in is
    (`chrome_dark`); `None` for a rect the shot holds none of."""
    width, height, channels, rows = png_rows(path)
    x, y, w, h = (int(v) for v in rect)
    x0, y0 = max(x + 8, 0), max(y + 48, 0)
    x1, y1 = min(x + w - 8, width), min(y + h - 8, height)

    def most(colours: dict[bytes, int]) -> tuple[bytes, int]:
        ground, count = max(colours.items(), key=lambda item: item[1])
        return ground, count

    def dark(pixel: bytes) -> bool:
        return (0.2126 * pixel[0] + 0.7152 * pixel[1] + 0.0722 * pixel[2]) / 255 < 0.5

    counts: dict[bytes, int] = {}
    for row in rows[y0:y1:2]:
        for at in range(x0 * channels, x1 * channels, 2 * channels):
            pixel = row[at:at + 3]
            counts[pixel] = counts.get(pixel, 0) + 1
    total = sum(counts.values())
    if total == 0:
        return None
    ground, most_shown = most(counts)
    # The window's own chrome: the band under the shell's bar, where the app's header and
    # toolbar stand in the theme it wears. A window whose content keeps a ground of its own — a
    # web page's paper, an ebook's page — shows that in its most common colour, so the appearance
    # it drew is read here too: a frame from the appearance before is the other one in both.
    chrome_band: dict[bytes, int] = {}
    for row in rows[y0:min(y0 + 24, y1):2]:
        for at in range(x0 * channels, x1 * channels, 2 * channels):
            pixel = row[at:at + 3]
            chrome_band[pixel] = chrome_band.get(pixel, 0) + 1
    chrome = most(chrome_band)[0] if chrome_band else ground
    return {"drawn_percent": round(100 * (total - most_shown) / total, 2),
            "ground": ground.hex(), "ground_dark": dark(ground),
            "chrome": chrome.hex(), "chrome_dark": dark(chrome)}


def theme_shown(shown: dict, said: bool) -> bool:
    """Whether the window whose pixels are `shown` is in the appearance `said`: its own ground
    where the app fills the window with it, or the chrome its header stands in where the content
    keeps a ground of its own."""
    return said == shown["ground_dark"] or said == shown["chrome_dark"]


def row_of(session: Session, window: dict | None, name: str) -> dict | None:
    """The row `name` in the app window's own sidebar: a control with those words
    drawn in the window's leading column, below its header — never the desktop's
    tab of a window named by the same words. Test the point we will press.
    A wide group heading can start inside the leading strip and stand higher
    than the sidebar row with the same name (Today in Tasks' Done list)."""
    if window is None or window.get("rect") is None:
        return None
    x, y, w, _h = window["rect"]
    places = [target for target in targets_of(session, [name])
              if target.get("name") == name and drawn(target)
              and target["rect"][1] > y + 30
              and x <= target["rect"][0] + target["rect"][2] / 2 <= x + min(320.0, w / 2)]
    return min(places, key=lambda target: target["rect"][1]) if places else None


def show_sidebar(session: Session, window: dict | None, name: str) -> bool:
    """Nothing when the row `name` stands in the window's sidebar already; else press
    the window's own Show sidebar, where the window is narrow enough to show one
    column at a time and keeps its places behind that button: what a person does
    before they pick a place there. Answers whether it pressed it."""
    if row_of(session, window, name) is not None:
        return False
    if window is None or window.get("rect") is None:
        return False
    x, y, w, h = window["rect"]
    for target in targets_of(session, ["Show sidebar"]):
        if target.get("name") != "Show sidebar" or not drawn(target):
            continue
        tx, ty, tw, th = target["rect"]
        if tx >= x and ty >= y and tx + tw <= x + w and ty + th <= y + h:
            session.click_at(tx + tw / 2, ty + th / 2)
            return True
    return False


def window_area(window: dict | None) -> list | None:
    """Where `window` draws its content, as `(x, y, w, h)` of the desktop: the app's own surface,
    below the window's bar, so its tab and bar controls — a window named after the row it opens —
    stand outside it. The window's rect serves where its row names no surface."""
    surface = (window or {}).get("surface") or {}
    geometry = surface.get("geometry")
    if geometry and len(geometry) == 4:
        return [float(v) for v in geometry]
    area = (window or {}).get("rect")
    return area if area is not None and len(area) == 4 else None


def press(session: Session, selector, verb: str = "activate", window: dict | None = None,
          *, lookup=None, before_press=None) -> dict:
    """Press the control `selector` names, as a person's pointer does; `verb`
    opens its context menu where the control offers one.

    A control the selector named by its words is pressed by them: one action can
    draw more than one control — a question's Allow and Don't allow both run the
    record's `resolve` — and a press by what it does lands on the first of them
    drawn, not on the one named. The identity answers for a control that has no
    words of its own (a row the app names by its id), and `{"key": ..}` presses a
    control by the stable key its view gave it, which its words may share with
    another. A window-scoped lookup must still find the same enabled pointer
    target just before the press."""
    def available():
        # A form can already show Save while validating the last edit.
        # Read the bounds again when the button accepts a press.
        if lookup is not None:
            found = lookup()
            return found if found and found.get("pressable") is True else None
        found = control(session, selector)
        return found if found and found.get("pressable", True) else None

    target = until_shown(f"the control {selector!r} to accept a press", available, PRESS_WITHIN)
    if before_press is not None:
        if not drawn(target) or not getattr(session, "click_at", None):
            raise Failed("expected a visible chooser control")
        before_press(selector, target)
    identity = target.get("identity") or ""
    # A pointer press where the control is drawn, as the person's own: an assistive activation
    # (a press by name) names no press of theirs, so a call it makes runs as the app's own and
    # asks before it changes anything — and a walk answers no question. Where the control is
    # drawn, the press lands on it.
    click_at = getattr(session, "click_at", None)
    # A window-scoped press must never fall back to a desktop-wide activation.
    if lookup is not None:
        if verb != "activate" or not drawn(target) or available() != target:
            raise Failed(f"the control {selector!r} changed before the press")
        x, y, w, h = part_to_press(selector, target)
        return click_client(session, target["guard"], (x + w / 2, y + h / 2))
    if verb == "activate" and click_at and drawn(target):
        x, y, w, h = part_to_press(selector, target)
        return click_at(x + w / 2, y + h / 2)
    # A control named by its stable key is pressed by it, whatever it is called and whatever
    # else is called the same.
    if isinstance(selector, dict) and "key" in selector:
        return session.click_doing(selector["key"], verb)
    # A control named by what it is is pressed by it where that is its alone: each row's Delete
    # says its own row's key, though all of them say the same words.
    named_by_doing = isinstance(selector, dict) and "doing" in selector
    if (named_by_doing and ID_SEP in identity
            and len(session.targets(identities=[identity])) == 1):
        return session.click_doing(identity, verb)
    name = (target.get("name") or "").strip()
    # A name more than one window or surface goes by is pressed on the control this step found,
    # as a person's click lands on the control they mean: the session presses the one whose
    # control stands there, told apart by where it stands to the pixel.
    scoped = getattr(session, "click_named_within", None)
    if name:
        rect = target["shown"] if "shown" in target else target.get("rect")
        if window is not None and scoped is not None and rect and len(rect) == 4 and drawn(target):
            tx, ty, tw, th = (float(v) for v in rect)
            at = [tx + tw / 2 - 1.0, ty + th / 2 - 1.0, 2.0, 2.0]
            return scoped(name, at, verb)
        return session.click_named(name, verb)
    # Two controls run one action with different arguments (a question's Allow and Don't
    # allow both answer its record's `resolve`): the identity names either, and the press goes
    # by the control's own name instead.
    if ID_SEP in identity and len(session.targets(identities=[identity])) == 1:
        return session.click_doing(identity, verb)
    raise Failed(f"the control {selector!r} is neither named nor does an action")


#: The ops by which a step opens an app: asking for it, or pressing what opens it.
OPENING_OPS = ("open", "launch", "key", "chord", "click", "click_at", "press", "choose",
               "choose_result", "files_row")


#: How long a press waits for the control it names to be drawn: a window that has just opened,
#: or changed what it shows, offers it a frame or two later.
PRESS_WITHIN = 10.0


def hover(session: Session, selector: str, deadline: float = 20.0) -> dict:
    """Rest the pointer on the control `selector` names: what a row's own
    controls appear for."""
    target = until_shown(f"the control {selector!r} to rest on",
                         lambda: control(session, selector), deadline)
    x, y, w, h = target["rect"]
    session.control({"op": "pointer_move", "x": x + w / 2, "y": y + h / 2})
    return target


# --- a person's other devices -----------------------------------------------------------------

# The provider the device's daemon issues the one-use code a new device joins with under: the
# action Settings' Add a device asks it for. The walk asks the daemon itself, as the page does;
# the listing gives a device provider's rows only when it is named, never in the whole catalogue.
DEVICE_TICKET = ("tilo.device", "devices", "issue")
# The credential a device's daemon spends at its first start to become its person's: the name the
# unit hands it in `$CREDENTIALS_DIRECTORY`.
TICKET_CREDENTIAL = "tilo.ticket"


def profile_socket(runtime: str, profile: Path) -> Path:
    """The native socket of the daemon serving `profile` on a computer whose daemon is the
    system's: `tilo_device_identity::login::daemon::profile_sockets` names it by an FNV-1a hash
    of the profile's path in the account's runtime directory."""
    held = 0xCBF2_9CE4_8422_2325
    for byte in str(profile).encode():
        held ^= byte
        held = (held * 0x0000_0100_0000_01B3) & 0xFFFF_FFFF_FFFF_FFFF
    return Path(runtime) / "tilo" / f"profile-{held:016x}" / "native.sock"


def device_runtime(seat: str, name: str) -> Path:
    """The runtime directory a further device's daemon and its session share: one per device, as
    each device is a computer with a `/run/user/<uid>` of its own. The walk's first device runs
    on the seat itself; a second session on that seat would bind the same control, bus and sound
    sockets, and a session clearing it would take the other device's daemon socket with it."""
    return Path(seat) / f"tilo-device-{name}"


def devices_of(spec: dict) -> list[dict]:
    """The devices a walk names, in order, each `{"name", "session_args"?}`: `"devices":
    ["laptop", "phone"]`, or an entry as an object where one device starts differently (the
    laptop with two displays). The first is the device every op runs on unless it says
    otherwise; a walk naming none has one device, and its name is empty."""
    named = spec.get("devices") or []
    return [entry if isinstance(entry, dict) else {"name": entry} for entry in named] \
        or [{"name": ""}]


def session_args_of(spec: dict, variant: str, device: str | None = None) -> list[str] | None:
    """How a device's session starts in `variant`: the version's own arguments, then the device's
    (`--output` for a second display). `device` is the first device when None."""
    entries = devices_of(spec)
    entry = next((e for e in entries if e["name"] == device), None) if device else entries[0]
    args = list(spec[variant].get("session_args") or []) + list((entry or {}).get("session_args")
                                                                or [])
    return args or None


# Where a walk's devices hear each other: the sessions are beside each other on this host's
# loopback, and the network a check's machine has carries no multicast between them (as the
# session's own multi-device tests start their devices, crates/desktop/session/tests/common).
LAN_NETWORKS_ENV = "TILO_LAN_NETWORKS"
# What a walk of several devices' sessions say: why a join or a sync did not land is the finding.
DEVICES_LOG = ("warn,tilo::launch_latency=info,tilo::join_flow=debug,tilo_session::layout=info,"
               "tilo_peer_state=debug,tilo_session::workspaces=debug,"
               "tilo_session::person_resources=debug,tilo_endpoint_reachability=debug,"
               "tilo_network_actor=debug,tilo_session::sync=debug")


def devices_env(spec: dict) -> dict | None:
    """The environment each device's session of the walk starts with: None for a walk of one.
    A further device is named as the walk names it when it pairs (`phone`); the first is the
    machine's own."""
    if len(devices_of(spec)) < 2:
        return None
    return {LAN_NETWORKS_ENV: "127.0.0.1", "RUST_LOG": os.environ.get("RUST_LOG", DEVICES_LOG)}


def first_device_env(state: Path, spec: dict) -> dict:
    """The environment the walk's own session starts with: where its local services listen, and for a walk of
    several devices what lets them meet; a walk of one adds nothing for devices."""
    return {**session_env(state), **(devices_env(spec) or {})}


def split_on(op: dict, default: str | None) -> tuple[str | None, dict]:
    """The device an op runs on and the op without that word: `{"on": "phone", "must": [...]}`
    runs `must` on the phone, an op saying nothing runs on the step's device (`default`, the
    step's own `"on"`), and None means the first device."""
    if "on" not in op:
        return default, op
    rest = {key: value for key, value in op.items() if key != "on"}
    return op["on"], rest


def at_path(value, path: str):
    """What `path` names in an action's answer: dotted keys and list places
    (`layout.displays.0.rect`), `[key=value]` for the first entry of a list whose
    field reads so (`devices[label=phone].id`), and `#len` at the end for how many a
    list or map holds. None where the answer has no such place."""
    path, _, measure = path.partition("#")
    at = value
    for part in filter(None, path.split(".")):
        key, _, test = part.partition("[")
        if key:
            if isinstance(at, dict):
                at = at.get(key)
            elif isinstance(at, list) and key.isdigit() and int(key) < len(at):
                at = at[int(key)]
            else:
                return None
        if test:
            field, _, wanted = test.rstrip("]").partition("=")
            if not isinstance(at, list):
                return None
            at = next((item for item in at if isinstance(item, dict)
                       and str(item.get(field)) == wanted), None)
    if measure == "len":
        return len(at) if isinstance(at, (list, dict)) else None
    return at


def seconds_since(text):
    """How many seconds ago the ISO-8601 time `text` names, or None when it names none: what a
    step holds a time an app or its program wrote to, so a value left from an earlier run is not
    read as one written now."""
    try:
        when = datetime.datetime.fromisoformat(str(text).replace("Z", "+00:00"))
    except ValueError:
        return None
    if when.tzinfo is None:
        when = when.replace(tzinfo=datetime.timezone.utc)
    return (datetime.datetime.now(datetime.timezone.utc) - when).total_seconds()


def choices_of(row: dict) -> dict:
    """The first answer a catalogue row's action offers for each parameter that offers some: the
    values its `choices` name (a device's handle, a folder to save to), else its schema's `enum`,
    or the `const` of its first `oneOf`. What a person picks from a list, the walk picks the first
    of."""
    found = {}
    for param in (row.get("action") or {}).get("params") or []:
        schema = param.get("schema") or {}
        offered = (param.get("choices")
                   or schema.get("enum")
                   or [o.get("const") for o in schema.get("oneOf") or []
                       if isinstance(o, dict) and "const" in o])
        if offered:
            found[param["name"]] = offered[0]
    return found


def filled(arg, kept: dict):
    """`arg` with each `{name}` a walk kept replaced by its value: a string that is
    only `{name}` becomes the value itself (a revision stays a number), one that
    names it among other words gets it as text. `{pick:param}` is the resource an
    action's picking parameter offers (see `Walk.pick_arguments`)."""
    if isinstance(arg, str):
        for name, value in kept.items():
            if arg == f"{{{name}}}":
                return value
        for name, value in kept.items():
            arg = arg.replace(f"{{{name}}}", value if isinstance(value, str)
                              else json.dumps(value))
        return arg
    if isinstance(arg, dict):
        return {key: filled(inner, kept) for key, inner in arg.items()}
    if isinstance(arg, list):
        return [filled(inner, kept) for inner in arg]
    return arg


class Devices:
    """The person's devices a walk drives: one headless session each, of the same person, on
    this host. The first is the walk's own session; each further one is a session on a state
    of its own, with its own device key, added the way a person adds one (Add a device on the
    first, the one-use code it prints spent as the new device's ticket at its first start), and
    shown the workspace the first one is in. They meet over the local network, as two devices of
    one person on one network do."""

    def __init__(self, first: str, session: Session):
        self.order = [first]
        self.sessions: dict[str, Session] = {first: session}
        #: The device daemons each further device started: the session's, as a device's own
        #: service is, and stopped with the walk.
        self.daemons: list[subprocess.Popen] = []
        #: Each further device's daemon by the device's name, so one device can be switched off
        #: on its own ([`hang_up`]) and its model read offline from the ones that stay.
        self.device_daemons: dict[str, subprocess.Popen] = {}
        #: Each further device's runtime directory, which its daemon and its session share: its
        #: own, never the seat the first device runs on.
        self.device_runtimes: dict[str, Path] = {}
        # What fell short of making the devices one person's in one workspace: every step after
        # it says what that leaves out, so the walk goes on and this is kept in its report.
        self.trouble: list[str] = []
        # How long each further device took to become the person's and come up, by phase
        # (`prepare`, `pair`, `start`, `meet`), in milliseconds: what a walk of devices waits.
        self.took: dict[str, dict[str, int]] = {}

    def lap(self, name: str, phase: str, began: float) -> float:
        now = time.monotonic()
        self.took.setdefault(name, {})[phase] = round((now - began) * 1000)
        return now

    @property
    def first(self) -> str:
        return self.order[0]

    def session(self, name: str | None) -> Session:
        name = self.first if name in (None, "") else name
        if name not in self.sessions:
            raise Failed(f"the step names a device the walk has not: {name!r} "
                         f"(it has {', '.join(self.order)})")
        return self.sessions[name]

    def further(self) -> list[str]:
        return self.order[1:]

    def add(self, name: str, state: Path, *, apps: str, tapps: list[Path], out: Path, tag: str,
            session_args: list[str] | None, env: dict | None = None) -> Session:
        """Add `name` as the person's next device and start its session on `state`, which
        `prepare_state` has made: the first device prints the one-use code a new computer joins
        with, and the new device's daemon spends it as its `tilo.ticket` credential at its first
        start, as a machine set up without anyone at it does. Its session then starts as that
        person, in the workspace the first one shows."""
        first = self.sessions[self.first]
        logs = out / "logs"
        logs.mkdir(parents=True, exist_ok=True)
        began = time.monotonic()
        # The code the daemon prints for a new device of the person's: the device action Settings'
        # Add a device runs, asked through the desktop's own dispatch. A walk joins devices without
        # opening the page, and the page and the walk ask the same daemon for the same kind of
        # one-use code.
        answer = first.invoke(*DEVICE_TICKET, {})
        ticket = value_of(answer)
        if isinstance(ticket, dict):
            ticket = ticket.get("ticket")
        if not str(ticket).startswith("tilo1"):
            raise Failed(
                f"the new device's code: Add a device answered {json.dumps(answer)[:300]}")
        if not str(ticket).startswith("tilo1"):
            raise Failed("Add a device copied no ticket")
        # The ticket stays out of every log and argument: it is handed to the new device's daemon
        # as the credential it spends once, from a private directory.
        credentials = state / "credentials"
        credentials.mkdir(mode=0o700, parents=True, exist_ok=True)
        ticket_file = credentials / TICKET_CREDENTIAL
        ticket_file.touch(mode=0o600)
        ticket_file.write_text(str(ticket))
        began = self.lap(name, "pair", began)
        # The device's own daemon, as a device's service is: it serves the profile named in its
        # environment, under this device's own runtime directory, and spends the ticket at its
        # start.
        account = real_apps.session_account()
        session_env = {**(env or {}),
                       "TILO_SESSION_MACHINE_DAEMON": "1",
                       "TILO_RUNTIME_PROFILE": str(state / "profile")}
        if account is None:
            # No account of its own to run a daemon as: the session starts the daemon it would
            # start on a developer's machine, over its own state.
            session_env.pop("TILO_SESSION_MACHINE_DAEMON")
            session_env.pop("TILO_RUNTIME_PROFILE")
        else:
            real_apps.hand_over(state, account)
            # This device is a computer of its own, so its daemon and its session share a runtime
            # directory of their own, never the seat the first device runs on: two sessions on
            # one seat bind the same control, bus and sound sockets, and a session that cleared
            # it would take the other device's daemon socket with it. The directory is the
            # account's and private from the daemon's first moment.
            seat = os.environ.get("TILO_SESSION_RUNTIME") or f"/run/user/{account.pw_uid}"
            runtime = device_runtime(seat, name)
            shutil.rmtree(runtime, ignore_errors=True)
            runtime.mkdir(mode=0o700, parents=True)
            os.chown(runtime, account.pw_uid, account.pw_gid)
            self.device_runtimes[name] = runtime
            session_env["TILO_SESSION_RUNTIME"] = str(runtime)
            daemon_env = {**OFFLINE, **os.environ, **(env or {}),
                          **real_apps.account_env(account, state),
                          "XDG_RUNTIME_DIR": str(runtime),
                          # The daemon certifies this device in the tree the session verifies it
                          # in (`dist/dev/nested-session.sh` names the same one): the ticket it
                          # spends writes this device's certificate there.
                          "TILO_IDENTITY_ROOT": str(state / "identity"),
                          "TILO_RUNTIME_PROFILE": str(state / "profile"),
                          "CREDENTIALS_DIRECTORY": str(credentials),
                          "TILO_APPS_DATA_DIR": str(state / "apps"),
                          "TILO_APPS_SYSTEM_DIR": str(state / "system"),
                          "TILO_RUNTIME_BUNDLE_DIR": str(state / "apps/runtimes"),
                          "TILO_LAUNCHER_TRUSTED_PUBLISHERS_FILE":
                              str(state / "keys/runtime-publishers.txt"),
                          "RUST_LOG": os.environ.get("RUST_LOG", DAEMON_LOG)}
            daemon_log = (logs / f"device-daemon-{tag}.log").open("w")
            daemon = subprocess.Popen(
                [*as_account(account), str(BUILD / "bin/tilo-runtime")],
                stdout=daemon_log, stderr=subprocess.STDOUT, env=daemon_env,
                start_new_session=True)
            self.daemons.append(daemon)
            self.device_daemons[name] = daemon
            endpoint = profile_socket(str(runtime), state / "profile")

            def daemon_died():
                said = ""
                with contextlib.suppress(OSError):
                    said = (logs / f"device-daemon-{tag}.log").read_text(
                        errors="replace")[-1200:]
                raise Failed(
                    f"the {name}'s device daemon ended ({daemon.returncode}): {said}")

            def listening() -> bool:
                """Whether the daemon's endpoint takes a connection: one that has bound its
                socket and not yet listened is no daemon to start a session beside, and a
                session that finds only the bound socket waits for an answer that is not there
                yet."""
                probe = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                try:
                    probe.connect(str(endpoint))
                    return True
                except OSError:
                    return False
                finally:
                    probe.close()

            until(f"the {name}'s device daemon",
                  lambda: listening()
                  or (daemon.poll() is not None and daemon_died()), 120, 0.1)
        session = Session(state)
        session.start(apps=apps, fresh=True, out=logs, tag=tag, tapps=tapps,
                      session_args=session_args, env=session_env,
                      app_publishers=[real_apps.app_publisher(first.state)])
        began = self.lap(name, "start", began)
        root = "identity/user-identity/pubkey.bin"
        if (state / root).read_bytes() != (first.state / root).read_bytes():
            raise Failed(f"the {name} joined as a different person")
        self.order.append(name)
        self.sessions[name] = session
        # The sheet the person added the device from is closed, as they close it.
        try:
            first.key("Escape")
        except Failed:
            pass
        try:
            self.show_same_workspace(name)
            self.lap(name, "meet", began)
        except Failed as error:
            self.lap(name, "meet", began)
            self.trouble.append(f"{name}: {error}")
            # What each device holds of the person, where they did not meet: their identity's
            # files (which of them founds the person's own workspace) and their workspaces.
            for device, at in ((self.first, first), (name, session)):
                identity = at.state / "config/tilo/identity"
                held = ((at.state_dump() or {}).get("held_workspaces")) if at.running() else None
                self.trouble.append(
                    f"{device}: identity holds {sorted(p.name for p in identity.iterdir()) if identity.is_dir() else None}; "
                    f"holds the workspaces {json.dumps(held)}")
            print(f"  the {name} is not in the {self.first}'s workspace: {error}", file=sys.stderr)
        return session

    def show_same_workspace(self, name: str) -> str:
        """Bring the workspace the first device shows to the front on `name`, as the person
        picks it there: a workspace that arrived from their list stands behind the one the
        device made for itself."""
        first, other = self.sessions[self.first], self.sessions[name]

        def front(session: Session) -> str | None:
            return held_workspace(session)

        workspace = until_value(f"the workspace the {self.first} shows", lambda: front(first), 30)

        def held() -> bool:
            tree = (other.state_dump() or {}).get("workspace_tree") or {}
            return any(w.get("id") == workspace for w in tree.get("workspaces") or [])

        until_value(f"the {name} to hold the {self.first}'s workspace", held, 60, 0.25)
        if front(other) != workspace:
            other.invoke(SHELL, "desktop:chrome", "switch-workspace", {"workspace": workspace})
            until_value(f"the {name} to show the {self.first}'s workspace",
                        lambda: front(other) == workspace, 30)
        return workspace

    def hang_up(self, name: str) -> None:
        """End the further device `name`'s session and its daemon, as a person switching that
        computer off: the workspace then reaches it no more, so a model it served reads offline
        from the devices that stay."""
        if name == self.first:
            raise Failed(f"the walk cannot hang up its first device ({name}): it is the one that "
                         f"stays")
        if name not in self.sessions:
            raise Failed(f"the walk has no device {name!r} (it has {', '.join(self.order)})")
        self.sessions[name].stop()
        daemon = self.device_daemons.pop(name, None)
        if daemon is not None:
            with contextlib.suppress(ProcessLookupError):
                os.killpg(daemon.pid, signal.SIGTERM)
            with contextlib.suppress(subprocess.TimeoutExpired):
                daemon.wait(30)
            self.daemons = [kept for kept in self.daemons if kept is not daemon]
        runtime = self.device_runtimes.pop(name, None)
        if runtime is not None:
            shutil.rmtree(runtime, ignore_errors=True)
        self.order = [kept for kept in self.order if kept != name]

    def stop(self) -> None:
        """Stop every further device's session and its daemon; the first is the walk's to stop."""
        for name in self.further():
            self.sessions[name].stop()
        for daemon in self.daemons:
            with contextlib.suppress(ProcessLookupError):
                os.killpg(daemon.pid, signal.SIGTERM)
            with contextlib.suppress(subprocess.TimeoutExpired):
                daemon.wait(30)
        self.daemons.clear()
        self.device_daemons.clear()
        for runtime in self.device_runtimes.values():
            shutil.rmtree(runtime, ignore_errors=True)
        self.device_runtimes.clear()


def start_devices(spec: dict, variant: str, session: Session, state: Path, out: Path,
                  apps: str, tapps: list[Path]) -> Devices | None:
    """The person's further devices the walk names, each paired to the first device's session
    `session` and started, or None for a walk of one device. Each device's state sits beside the
    first one's (`state-tl` and `state-tl-phone`)."""
    entries = devices_of(spec)
    if len(entries) < 2:
        return None
    devices = Devices(entries[0]["name"], session)
    try:
        for entry in entries[1:]:
            name = entry["name"]
            began = time.monotonic()
            own = state.parent / f"{state.name}-{name}"
            # Listed before the device's daemon starts: the walk's packages are signed with the
            # first device's key, which never leaves its state.
            prepare_state(own, apps, build=False, app_publishers=[real_apps.app_publisher(state)])
            devices.lap(name, "prepare", began)
            devices.add(name, own, apps=apps, tapps=tapps, out=out, tag=f"{variant}-{name}",
                        session_args=session_args_of(spec, variant, name),
                        env=devices_env(spec))
            print(f"==> {variant}: the {name} paired and up in "
                  f"{round((time.monotonic() - began) * 1000)} ms", file=sys.stderr)
    except BaseException:
        devices.stop()
        raise
    return devices


def steps_in_walk(spec: dict, only: list[str] | None = None) -> list[tuple[int, dict]]:
    """Keep original numbers and run each named step and its prerequisites once in order."""
    earlier = set()
    for step in spec["steps"]:
        required = step.get("requires", [])
        if not isinstance(required, list):
            raise Failed(f"{step['id']}: requires must list earlier step ids")
        for name in required:
            if not isinstance(name, str) or name not in earlier:
                raise Failed(f"{step['id']}: requires {name!r}, which is not an earlier step")
        earlier.add(step["id"])

    selected = set(only) if only is not None else earlier
    # Dependencies always point backwards, so one reverse pass includes their own setup too.
    for step in reversed(spec["steps"]):
        if step["id"] in selected:
            selected.update(step.get("requires", []))
    return [(index, step) for index, step in enumerate(spec["steps"], start=1)
            if step["id"] in selected]


def check_step_names(walked: list[tuple[Path, dict]], names: list[str]) -> None:
    """Fail before any session starts unless every step `names` exists in the walk(s): a run
    narrowed to steps walks its setup and those steps, and a name no step has is its own
    finding, said with the steps there are."""
    ids = {step["id"] for _path, spec in walked for step in spec["steps"]}
    unknown = [name for name in names if name not in ids]
    if unknown:
        raise Failed(f"no step {', '.join(map(repr, unknown))} in the walk: its steps are "
                     f"{', '.join(sorted(ids))}")


class Walk:
    """One version's walk: its session, its steps and what each one found."""

    def __init__(self, spec: dict, variant: str, out: Path, state: Path,
                 discover: bool = False, session: Session | None = None,
                 devices: Devices | None = None, machine: "MachineFiles | None" = None):
        self.spec = spec
        self.variant = variant
        self.v = spec[variant]
        self.out = out
        self.state = state
        # A walk being written: every step keeps the controls the version offered,
        # so the step file can name the one that is really there.
        self.discover = discover
        self.shots = out / "shots" / variant
        # A family's walks share one session per version: it is started once, and
        # each walk starts where the reset after the one before left the desktop.
        self.shared = session is not None
        self.session = session or Session(state)
        self.steps: list[dict] = []
        self.window: dict | None = None
        # The window the step's `open` answered (the last one it opened or raised): a step's
        # waits and presses look for the places behind that window's sidebar, and a walk that
        # names no app (the capabilities walk opens every one) has no window of its own to ask.
        self.opened_window: dict | None = None
        # What a sidebar fallback met when it found nothing to press: the window it looked at and
        # the controls inside it, kept on the failed step as the finding.
        self.sidebar_failure: dict | None = None
        # The step being walked: an op that finds nothing it was told to read names it, so a
        # finding says which walk's step it is and the family goes on.
        self.step_index = 0
        self.step_id = ""
        self.answered: dict[str, str] = {}
        self.resolves_sent: set[str] = set()
        self.chooser_app = self.chooser_start = None
        self.files_instance = None
        self.file_handler = None
        self.install_provider = None
        self.opening_file = None
        self.pending_answers = None
        self.installs_sent: set[str] = set()
        self.packages: dict[str, tuple[str, str, str, int]] = {}
        self.answer_workspace: str | None = None
        # The stand-in mail server a step started, stopped when the walk ends.
        self.mail: LocalMailServer | None = None
        # The stand-in server a speed test measures against, staged the same way.
        self.https: LocalHttpsServer | None = None
        # The frames a step's window drew when its `window_frames` first ran.
        self.frames_seen: dict[str, int] = {}
        # What stood where the app's window is at each shot of the step: see `shot`.
        self.shots_held: list[dict] = []
        # The stand-in services this walk started beside the session (op `serve`),
        # stopped when its session goes.
        self.services: list = []
        # The machine's files daemon and its device daemon, when this walk started its own
        # session on a machine it roots (a check's VM): a family's are the family's, stopped
        # with its session.
        self.machine: MachineFiles | None = machine
        self.daemon: MachineDaemon | None = None
        # What the run answered and a later step may name: a stand-in's address,
        # a provider's id (`{"served": "provider.id"}`), a page server's address.
        self.served: dict = {}
        # The pages a `serve` step put on this machine's loopback.
        self.pages: ThreadingHTTPServer | None = None
        # The person's further devices, where the walk names them (`"devices"`): a family's
        # are started once with its session, a walk of its own starts them after its own.
        self.devices = devices
        # The device the op being run is on (None: the first), and the theme it shows.
        self.device: str | None = None
        self.step_on: str | None = None
        # The theme the walk last left each device in, once it has set one: what a theme
        # op is held against, so asking for the theme already shown changes nothing.
        self.dark: bool | None = None
        self.darks: dict[str, bool | None] = {}
        # How long the walk has waited for the shell to draw a theme it switched to: part of a
        # step's time a baseline that never waited for it does not hold.
        self.theme_waited_ms = 0
        # What an op kept of an answer (`op_use`'s `keep`), for the ops after it.
        self.kept: dict = {}
        # The controls the step's last op looked at, where it looked at all of them: the
        # step's end reads that look rather than asking for the same controls again. Any op
        # after it changes the surface, and puts this back.
        self.listed: list[dict] | None = None
        # When the walk's first step began, by the session log's clock: its opens are the
        # launches of its app the log records after it.
        self.began_epoch = time.time()
        # Whether a step asked for this walk's app: a walk that did and finds no open of it in the
        # session's launch timings records that, rather than nothing measured.
        self.asked_open = False
        # How busy the machine was at each ask for this walk's app, and when the walk read its
        # opens: what each open's time is read beside.
        self.samples: list[dict] = []

    def asking(self) -> None:
        """A step asks for this walk's app now."""
        self.asked_open = True
        self.samples.append(machine_sample())

    def launch_stages(self, app: str, since: float) -> dict[tuple[str, str], dict]:
        """The session's launch timings of `app` since `since`, by launch: a launch is named by
        its id within the session that ran it, so a walk that restarts the session counts launches
        from one again."""
        by_launch: dict[tuple[str, str], dict] = {}
        for line in real_apps.launch_lines(self.session.log()):
            if line.get("package_id") != app or line["epoch"] < since - 0.05:
                continue
            key = (line.get("launch_generation", ""), line.get("launch_id", ""))
            by_launch.setdefault(key, {})[line["stage"]] = line
        return by_launch

    def opens(self) -> list[dict]:
        """Every open in this walk that started its app, as the session's launch timings
        record it: the first is the app's cold open, each later one follows the app's quit (its
        last window closed, or it was ended). Each says how long from the ask to the frame that
        showed the window (`ms`), and where that went: the launcher's start (`spawn_ms`) and the
        window's mapping (`map_ms`). An open with no presented frame says so (`never_shown`)."""
        ident = self.v.get("id")
        if ident is None:
            return []
        by_launch = self.launch_stages(ident, self.began_epoch)
        samples = [*self.samples, machine_sample()]
        found = []
        for (_generation, launch_id), stages in by_launch.items():
            if "spawned" not in stages:
                continue
            record = {"open": "cold" if not found else "after a quit", "launch_id": launch_id,
                      "spawn_ms": round(int(stages["spawned"]["request_to_spawn_us"]) / 1000)}
            if "mapped" in stages:
                record["map_ms"] = round(int(stages["mapped"]["spawn_to_map_us"]) / 1000)
            if "presented" in stages:
                record["ms"] = round(int(stages["presented"]["request_to_first_present_us"]) / 1000)
            else:
                record["never_shown"] = True
            record.update(machine_during(samples, stages["spawned"]["epoch"]))
            found.append(record)
        if self.asked_open and not found:
            found.append({"open": "cold", "never_shown": True, "unlogged": True})
        return found

    def hold_open(self, record: dict, budget: int | None) -> None:
        """Record the app's first frame for the step that opened it: the press the step begins
        with to the frame that first showed the app's window, read from the session's own
        launch timings on the same clock as the walk (`record["open_ms"]`, and where the time
        went in `record["open_where"]`). That frame can be an empty window; the wait a person
        feels is `record["content_ms"]`, the press to the step's own waits being met. A step
        that gave `budget` did not walk when its first frame is slower; one whose open the
        timings record not at all records none, and a step that gave no budget is not failed
        for it."""
        # The press is the op that opened or launched the app, or the person's own press that
        # did (Enter on a search result, a click on it): a step that only finds a window another
        # step opened (a device showing what the first one opened) pressed nothing, and waits for
        # no first frame of its own.
        pressed = next((op["epoch"] for op in record["ops"]
                        if any(kind in op for kind in OPENING_OPS) and "epoch" in op), None)
        ident = next((op["window_of"] for op in record["ops"] if "window_of" in op), None)
        if pressed is None or ident is None:
            if budget is not None:
                raise Failed("a step with a budget opens no app this walk presses for")
            return
        app = ident if "." in ident else real_apps.app_id(ident)
        # The window maps before the frame that shows it is presented: what a person waits for
        # is that frame, so the open is read once it is there.
        opened = until_value(f"the session to present {app}'s first frame",
                             lambda: self.opened_since(app, pressed), 15)
        record["open_ms"] = opened["ms"]
        record["open_where"] = opened["where"]
        if budget is not None and opened["ms"] > budget:
            raise Failed(
                f"the open took {opened['ms']} ms from the press to the frame that showed its "
                f"window, over its budget of {budget} ms ({opened['where']})")

    def opened_since(self, app: str, pressed: float) -> dict | None:
        """The last open of `app` the session's launch timings record from `pressed` on: how
        long from the press to the frame that first showed its window (`ms`), and where that
        went (`where`): the press to the session's request, then the launcher's start, the
        window's mapping and the frame that showed it."""
        opens = []
        for stages in self.launch_stages(app, pressed).values():
            if "presented" not in stages or "spawned" not in stages:
                continue
            presented = stages["presented"]
            # The session logs the instant it presented the frame; a session built before it did
            # is read by the line's own clock, which is the same moment.
            shown = float(presented["epoch"])
            if "presented_epoch_us" in presented:
                shown = int(presented["presented_epoch_us"]) / 1_000_000
            said = []
            if "requested" in stages:
                said.append(f"press to request "
                            f"{round((float(stages['requested']['epoch']) - pressed) * 1000)} ms")
            said.append(f"spawn {int(stages['spawned']['request_to_spawn_us']) / 1000:.0f}")
            if "mapped" in stages:
                said.append(f"map {int(stages['mapped']['spawn_to_map_us']) / 1000:.0f}")
            said.append(f"present {int(presented['map_to_first_present_us']) / 1000:.0f}")
            opens.append({"ms": round((shown - pressed) * 1000), "where": ", ".join(said)})
        return max(opens, key=lambda found: found["ms"]) if opens else None

    def targets(self) -> list[dict]:
        """The controls the desktop offers now, as the walk records them where a
        step could not be walked: a name or an identity, and where it is."""
        return [{"name": t.get("name"), "identity": t.get("identity"), "rect": t.get("rect"),
                 "level": t.get("level")}
                for t in self.session.targets()]

    def identity(self, target: dict | None) -> dict:
        """The identity of the control an op found, in a walk being written: the stable id a step
        names it by (`{"doing": ..}` or the whole of it), so a later edit to its words leaves the
        step's address alone. A walk that only walks records none, and its answers stay what a
        person got."""
        if not self.discover or not target or not target.get("identity"):
            return {}
        # The identity's end is what `{"doing": ..}` names: the action a control runs, the field
        # it edits, or — for a control its view answers itself (`tilo.view`) — its view's key,
        # the same in every language and build, and each row's its own.
        return {"identity": target["identity"], "identity_name": target.get("name"),
                "doing": target["identity"].rsplit(ID_SEP, 1)[-1]}

    def actions(self, only_app: bool = False) -> list[dict]:
        """The actions the desktop lists now, in the words a person's palette
        reads: what a verb with no control still is. Every application's, unless
        `only_app` keeps this app's — listed as that application's alone — so a
        step that could not be walked says what was published beside what it
        wanted."""
        rows = self.session.actions(app=self.v.get("id") if only_app else None)
        return [{"title": (a.get("action") or {}).get("action_label"),
                 "operation": (address(a) or ("", ""))[1],
                 "application": a.get("app_id"), "resource": (address(a) or ("", ""))[0]}
                for a in rows
                if address(a) and (not only_app or a.get("app_id") == self.v.get("id"))]

    def shot(self, name: str) -> str:
        path = self.shots / f"{name}.png"
        self.session.snapshot(path)
        # What stood where the app's window is when the shot was taken: the window as the shell
        # and the compositor hold it, the appearance the shell wears and the one the app says it
        # draws with. A shot that shows something other than the app says from this why.
        if self.v.get("id") is not None:
            mode, shell_draws_dark = self.dark_now()
            window = self.window_of()
            shown = None
            if window is not None and window.get("active") is True and window.get("rect"):
                shown = window_pixels(path, window["rect"])
            said = (window or {}).get("app_draws_dark")
            said = shell_draws_dark if said is None else said
            if shown is not None and said is not None and not theme_shown(shown, said):
                # The display holds the frame the window presented last: an app that took a new
                # appearance draws it on its next frame, and a shot taken before that frame holds
                # the appearance before. Wait for that frame — the window's commit, then the
                # display's compose of it — and look again. A window that keeps drawing the other
                # appearance is the step's check to fail; this waits for the frame, not past it.
                committed = (window or {}).get("frames") or 0
                presented = self.session.presented_frames()
                try:
                    until_value(f"{self.v.get('id')} to draw again in the appearance it says",
                                lambda: ((self.window_of() or {}).get("frames") or 0) > committed,
                                self.THEME_FRAME_WITHIN, 0.05)
                except Failed:
                    pass
                try:
                    until_value(f"the display to present {self.v.get('id')}'s frame",
                                lambda: self.session.presented_frames() > presented, 20, 0.02)
                except Failed:
                    pass
                self.session.snapshot(path)
                mode, shell_draws_dark = self.dark_now()
                window = self.window_of()
                shown = None
                if window is not None and window.get("active") is True and window.get("rect"):
                    shown = window_pixels(path, window["rect"])
            self.shots_held.append({"shot": name, "window": window, "pixels": shown,
                                    "mode": mode, "shell_draws_dark": shell_draws_dark,
                                    "app_draws_dark": (window or {}).get("app_draws_dark")})
        return str(path)

    def require_shown(self, targets: list[dict] | None = None) -> None:
        """The app's window shows the app: under the window's own bar it draws at least one
        named control. A window with only its bar is what a person meets when the app's view
        failed — a blank window — and no step waiting on this or that control catches it when
        the step's state is one the app still renders something of. Every step the walk leaves
        a window open in reads this, so a blank window fails wherever it appears, in an app the
        walk had a step for and in one it did not. A window on a strip that is not in front is
        not one a person reads: it is drawn in that strip's band, and the controls it holds stand
        where the app laid them out, so nothing of them is read against the band's frame.
        `targets` is the step's one listing of the
        controls, where it has read one already: a step looks at the surface once and both
        checks read that look."""
        window = self.window_of()
        if window is None or window.get("rect") is None:
            return
        if window.get("active") is not True:
            return
        x, y, w, h = window["rect"]
        if targets is None:
            targets = self.session.targets()
        for target in targets:
            name = (target.get("name") or "").strip()
            if not name or not drawn(target):
                continue
            tx, ty, tw, th = target["rect"]
            # The window's own bar, and the shell's chrome about the window, are not the
            # app's: what it draws stands under them, inside its frame.
            if ty < y + 40:
                continue
            if tx >= x and ty >= y and tx + tw <= x + w and ty + th <= y + h:
                return
        raise Failed(
            f"the window of {self.v.get('id')} draws nothing of the app under its bar: "
            "a blank window")

    def window_of(self) -> dict | None:
        """The window of the app this walk opens, as the shell holds it."""
        ident = self.v.get("id")
        if ident is None:
            return None
        found = next((w for w in self.session.windows(ident) if w.get("app_id") == ident), None)
        if found is not None:
            self.window = found
        return found

    def ask_to_open(self, app, deadline, answer, search=None, *, question_within=None):
        """Press only the network question raised by this open. A hosted app
        can draw before the question arrives, even if the person declines."""
        self.asking()
        began = time.monotonic()
        workspace = person = opening = None
        previous = set()
        since_ms = 0

        def before_open(row=None, invocation=None):
            nonlocal workspace, person, opening, since_ms
            workspace = held_workspace(self.session)
            if answer != "Allow" or not workspace or self.answer_workspace not in (None, workspace):
                raise Failed("expected a network answer in the workspace in front")
            if row is not None and (
                    row.get("provider") != f"workspace:{workspace}" or row.get("app_id") != app
                    or row.get("resource", {}).get("id") != f"app.{app}"
                    or row["resource"].get("kind") != "applications.app"
                    or row["action"].get("contract", {}).get("availability") != {"state": "available"}):
                raise Failed(f"expected this workspace's available open of {app}")
            person = session_person(self.session)
            opening = invocation
            rows = self.invocations(workspace, launch=True)
            if any(r.get("asked") for r in rows):
                raise Failed("an earlier question is still waiting before launch")
            previous.update(r.get("id") for r in rows)
            if opening and opening in previous:
                raise Failed("reused launch invocation")
            since_ms = int(time.time() * 1000)

        if search:
            self.session.chord("Super", "Space")
            # A single type request dispatches every key in one compositor turn.
            # Let earlier results refresh the field between keystrokes, as on a VM.
            query = search.lower()
            for letter in query:
                self.session.type(letter)
            results = self.session.wait_search_rows(query, [search], min(deadline, 10))
            first = results["rows"][0]["title"]
            if first != search:
                raise Failed(f"search for {search!r} selected {first!r}")
            if answer is not None:
                before_open()
            entered = self.session.key("Enter")
            if answer is not None and entered != {"ok": {}}:
                raise Failed("the shell did not acknowledge the launch from search")
            took = {"search": search}
        else:
            if answer is None:
                answered = self.session.open(app)
            else:
                answered = self.session.open(app, deadline, before_open=before_open)
            if isinstance(answered, dict) and ("Failed" in answered or "Refused" in answered):
                raise Failed(
                    f"opening {app} answered {json.dumps(answered)[:800]}")
            took = dict(self.session.opened_took)
        asked = round((time.monotonic() - began) * 1000)
        took["asked_ms"] = asked
        if answer is not None:
            self.allow_launch(app, workspace, person, opening, previous, since_ms,
                              deadline if question_within is None else question_within)
        return began, took

    def allow_launch(self, app, workspace, person, opening, previous, since_ms, deadline):
        """The question has its own id. Both buttons resolve it, so match
        its typed request, the record on the button and the exact answer."""
        pinned = None

        def current():
            if held_workspace(self.session) != workspace or session_person(self.session) != person:
                raise Failed("the workspace or person changed during launch")
            rows = self.invocations(workspace, launch=True)
            for row in rows:
                if opening and row.get("id") == opening:
                    by = row.get("by") or {}
                    if (row["status"] != "ended" or row.get("action") != f"app.{app}#open"
                            or by.get("kind") != "person" or by.get("id") != person):
                        raise Failed("the recorded open disagrees with the launch")
                if row.get("asked") and row["status"] != "waiting":
                    raise Failed("unexpected question state during launch")
            return rows

        def ready():
            nonlocal pinned
            waiting = [r for r in current() if r.get("asked")]
            if not waiting and pinned is None:
                # Absence is inconclusive, even with a visible window. A grant
                # and a restriction can both suppress a question.
                return None
            if len(waiting) != 1 or asks_since_start(waiting, since_ms) != waiting:
                raise Failed("missing, stale or ambiguous launch question")
            q, = waiting
            ident, asked = q["id"], q["asked"]
            check_question(q, workspace, app, "session.asks#answer", None, "approve", person, since_ms)
            name = asked["by"]["program"].get("name")
            if (ident == opening or ident in previous or ident in self.resolves_sent
                    or not isinstance(name, str) or not name
                    or asked.get("words") != f"{name} wants to use the internet"
                    or asked.get("verb") != "Allow" or asked.get("name") != "Allow"
                    or asked["offers"] != ["approve", "decline"] or asked.get("pressed")
                    or asked.get("form") or asked.get("destructive") or asked.get("retry")
                    or asked.get("decline") == "Allow"):
                raise Failed(f"unexpected launch question for {app}")
            device = asked["record"].get("device")
            if device is not None:
                own = (self.session.state_dump().get("peers") or {}).get("own") or {}
                if not device or own.get("publisher") != device or own.get("user") != person:
                    raise Failed("launch question for another device")
            if pinned is not None and pinned != q:
                raise Failed("launch question changed before the press")
            pinned = q
            # invocation_record_action and answer_key name the particular
            # answer the button runs. A press by name can hit a different card.
            key = ID_SEP.join((ident, "approve", ASKED_RESOLVE))
            targets = [t for t in self.session.targets(identities=[key], prefixes=["Allow"])
                       if drawn(t)]
            if not targets:
                return None
            if (len(targets) != 1 or targets[0].get("identity") != key
                    or targets[0].get("name") != "Allow" or targets[0].get("pressable") is not True):
                raise Failed("expected one Allow for the launch question")
            return key

        key = until_value(f"the question 'Allow' before {app} starts", ready, deadline)
        if ready() != key:
            raise Failed("launch answer changed before the press")
        ident = pinned["id"]
        self.answer_workspace = workspace
        self.resolves_sent.add(ident)
        if self.session.click_doing(key) != {"ok": {}}:
            raise Failed("the shell did not acknowledge the launch answer")
        self.op_must_not(["Allow", key])
        self.answered[ident] = "approve"
        if any(r.get("asked") or (r.get("id") == ident and r["status"] != "ended")
               for r in current()):
            raise Failed("a question still waits after the launch answer")

    def answered_window(self, app):
        """A card or a background window in another workspace cannot prove the open."""
        windows = [w for w in self.session.windows(app)
                   if w.get("app_id") == app and w.get("active") is True]
        if (len(windows) != 1 or type(windows[0].get("frames")) is not int
                or windows[0]["frames"] <= 0
                or window_workspace(self.session, windows[0]) != self.answer_workspace):
            raise Failed(f"expected the drawn window of {app} in the answering workspace")
        return windows[0]

    def launch(self, wait: bool = True, deadline: float = 120.0,
               answer: str | None = None, search: str | None = None) -> dict:
        """Open the app through the desktop's own launcher. Without `wait`, the
        walk goes on the moment the launcher takes it: what a person presses
        before the app is ready. `answer` requires the app's network question
        and the person's explicit press of its answer. Answers where
        the wait went: the catalogue listing that finds the app's row and the
        invoke that starts it (`listing_ms`, `invoke_ms` of the ask), the window
        (`window_ms`) and the app's own process and window (`up_ms`)."""
        began, took = self.ask_to_open(self.v["id"], deadline, answer, search)
        asked = took["asked_ms"]
        if wait:
            until_value(f"the window of {self.v['id']}", self.window_of, deadline)
            # The app's own process in the session's store, where the launcher
            # runs it from: a window without one is the shell's, not the app's.
            windowed = round((time.monotonic() - began) * 1000)
            took["window_ms"] = windowed - asked
            try:
                self.session.answering(self.v["id"], deadline)
            except Failed:
                if answer is not None:
                    raise
            if answer is not None:
                self.window = self.answered_window(self.v["id"])
            took["up_ms"] = round((time.monotonic() - began) * 1000) - windowed
        return took

    def close_window(self) -> None:
        window = self.window_of()
        if window is None:
            return
        self.session.invoke(SHELL, SHELL_RESOURCE, "close-tab",
                            {"tab": str(window["tab"])})
        until_value(f"the window of {self.v['id']} to close",
                    lambda: self.window_of() is None, 30)

    def quit_app(self) -> None:
        """End the app, not only its window: the next launch is a cold start,
        which is what a person who starts a note the moment it opens meets.
        A person quits an app by closing its last window, and the app ends with
        it; one that stays is ended as a person ends an app that will not."""
        window = self.window_of()
        if window is None:
            return
        self.close_window()
        try:
            until_value(f"the app {self.v['id']} to end",
                        lambda: not self.session.processes(self.v["id"]), 15)
        except Failed:
            # The app did not end on its own: a force quit is the person's own,
            # never a crash the shell reports.
            self.session.invoke(SHELL, SHELL_RESOURCE, "force-quit-app",
                                {"tab": str(window["tab"])})
            until_value(f"the app {self.v['id']} to end",
                        lambda: not self.session.processes(self.v["id"]), 30)

    def dark_now(self) -> tuple[str | None, bool | None]:
        """The appearance mode the person's settings name (`None` where they name none, and the
        host's scheme decides), and whether the shell draws dark now (`None` without a shell)."""
        found = self.session.control({"op": "settings"})
        settings = found.get("answer") or {}
        mode = (settings.get("appearance") or {}).get("mode")
        return (mode if mode in ("dark", "light") else None), found.get("draws_dark")

    def set_dark(self, dark: bool, before_switch=None) -> bool:
        """Switch the desktop's appearance through the action the person's Settings use,
        addressed where the settings provider keeps it: finding it by listing every action on
        the desktop waits on a catalogue that grows with what the person keeps, and the action
        has one address. Settings that name no mode name the one asked for, so every later op
        is held against a theme the walk chose; colours the desktop already draws are not
        waited on. `before_switch`, when given, runs just before the switch. Whether what the
        desktop draws changed."""
        def switch():
            if before_switch is not None:
                before_switch()
            self.session.invoke(SETTINGS, APPEARANCE, "set-dark-mode", {"on": dark})
            self.dark = dark

        if self.dark is None:
            mode, draws_dark = self.dark_now()
            drawn = draws_dark if draws_dark is not None else mode == "dark"
            if mode is None:
                switch()
                return drawn != dark
            self.dark = drawn
        if self.dark == dark:
            return False
        switch()
        return True

    def switch_shell_theme(self, dark: bool) -> bool:
        """Switch a walk of the shell to the theme named and wait for the shell to draw in it:
        it wears it, and has presented a frame since the switch. A theme it already draws
        waits for nothing. Whether what it draws changed."""
        before = []
        switched = self.set_dark(dark, lambda: before.append(self.session.presented_frames()))
        if switched:
            waited = time.monotonic()
            try:
                until_value(
                    f"the session to draw the {'dark' if dark else 'light'} theme",
                    lambda: self.dark_now()[1] in (None, dark)
                    and self.session.presented_frames() > before[0], 20, 0.02)
            except Failed:
                pass
            self.theme_waited_ms += round((time.monotonic() - waited) * 1000)
        return switched

    def theme_shot(self, name: str, dark: bool, spent=None) -> str:
        """The state `name` again, in the theme named: the person switches it and
        looks at what they had. `spent`, when given, hears how long the switch took."""
        if self.v.get("id") is None:
            # A walk of the shell has no app window to count frames of: the session itself
            # says how many frames it has presented, and which theme its shell wears.
            switch_began = time.monotonic()
            self.switch_shell_theme(dark)
            if spent is not None:
                spent("dark_switch", switch_began)
            return self.shot(f"{name}-{'dark' if dark else 'light'}")
        self.switch_app_theme(dark, spent)
        return self.shot(f"{name}-{'dark' if dark else 'light'}")

    #: How long a theme switch waits for the window to draw a frame in it.
    THEME_FRAME_WITHIN = 3.0

    def switch_app_theme(self, dark: bool, spent=None) -> dict:
        """Wait for both the window and display to advance across the switch.

        The compositor may already have presented the new window by the
        time we observe its commit. An idle display owes no further frame.
        The shot still checks the pixels against the app's appearance.
        """
        before = (self.window_of() or {}).get("frames") or 0
        presented = []
        began = time.monotonic()
        switched = self.set_dark(dark, lambda: presented.append(self.session.presented_frames()))
        took = {"asked_ms": round((time.monotonic() - began) * 1000)}
        if spent is not None:
            spent("dark_switch", began)
        if not switched:
            return took
        began = time.monotonic()
        # A window the walk has closed holds nothing to draw the theme: the display
        # alone shows the switch, and the frame after it is waited for below. A window
        # draws a new theme on its next frame or two; one that commits none (a window the
        # app host draws, an app that does not redraw for the theme) would hold every
        # switch for the whole wait, and the shots' pixels say which theme it shows anyway.
        if self.window_of() is not None:
            try:
                until_value(f"the app to draw again in the {'dark' if dark else 'light'} theme",
                            lambda: ((self.window_of() or {}).get("frames") or 0) > before,
                            self.THEME_FRAME_WITHIN, 0.05)
            except Failed:
                pass
            took["window_frame_ms"] = round((time.monotonic() - began) * 1000)
        began = time.monotonic()
        try:
            until_value(f"the display to present the {'dark' if dark else 'light'} theme",
                        lambda: self.session.presented_frames() > presented[0], 20, 0.02)
        except Failed:
            pass
        took["present_ms"] = round((time.monotonic() - began) * 1000)
        return took

    # -- the ops a step file may name ------------------------------------------------------

    def op(self, op: dict) -> dict:
        """One op of a step, as the step file writes it, and what it found. An op saying
        `"on": "phone"` (or every op of a step saying it) runs on that device of the walk's:
        each op acts on `self.session`, which is that device's session while it runs."""
        device, op = split_on(op, self.step_on)
        (name, value), = op.items()
        value = self.with_files(value)
        # An op after one that listed every control changes the surface: what it saw is not
        # what the step ends on.
        self.listed = None
        handler = getattr(self, f"op_{name}", None)
        if handler is None:
            raise Failed(f"the step names an op this walk has no way to do: {name!r}")
        if device in (None, "") or (self.devices is not None and device == self.devices.first):
            return handler(value) or {}
        if self.devices is None:
            raise Failed(f"the op names the device {device!r}, and the walk names no devices")
        return self.on_device(device, lambda: handler(value) or {})

    #: What a step writes for the folder of the workspace the session runs, where the person's
    #: files are (`files`): the workspace's id is minted per run, so no step can name it.
    FILES = "$FILES"

    def with_files(self, value):
        """`value` with every string's leading `$FILES` read as the person's files folder."""
        if isinstance(value, str):
            if value == self.FILES or value.startswith(self.FILES + "/"):
                return str(self.files()) + value[len(self.FILES):]
            return value
        if isinstance(value, list):
            return [self.with_files(item) for item in value]
        if isinstance(value, dict):
            return {key: self.with_files(item) for key, item in value.items()}
        return value

    def on_device(self, device: str, run):
        """`run()` with `device`'s session as the walk's: what it presses, reads and shoots is
        that device's. The first device's session and theme are back after."""
        own, own_dark = self.session, self.dark
        self.darks[self.devices.first] = own_dark
        self.session = self.devices.session(device)
        self.dark = self.darks.get(device)
        self.device = device
        try:
            return run()
        finally:
            self.darks[device] = self.dark
            self.session, self.dark = own, own_dark
            self.device = None

    def op_launch(self, value) -> dict:
        """Open the app, waiting for its window unless the value says not to, and
        answering the question the app asks before its process starts when the
        value names the answer (`{"answer": "Allow"}`). With `search`, type the
        app name into system search and press Enter on its first result."""
        options = value if isinstance(value, dict) else {"wait": value}
        wait = options.get("wait", True)
        began = time.monotonic()
        took = self.launch(wait=wait, deadline=float(options.get("deadline", 120)),
                           answer=options.get("answer"), search=options.get("search"))
        waited = None
        if wait:
            waited = round((time.monotonic() - began) * 1000)
        return {"opened": self.v["id"], "window_of": self.v["id"], "waited_ms": waited,
                **took}

    def window_control(self, selector):
        """The control `selector` names that stands in the window this step opened, where a name
        more than one surface goes by is told apart by where it stands — a row, and the window's
        tab and bar of the same words, are told apart by what stands in the app's content, below
        its bar, where a person's click lands. A control of the bar itself (the window's own Show
        sidebar) serves where the content holds none. The first of the name serves when the step
        opened no window or none stands in it."""
        found = control(self.session, selector)
        window = self.opened_window or self.window_of() or {}
        if found is None:
            return found

        def inside(area, target) -> bool:
            rect = target.get("rect")
            if not area or len(area) != 4 or not rect or len(rect) != 4:
                return False
            x, y, w, h = (float(v) for v in area)
            tx, ty, tw, th = (float(v) for v in rect)
            across, down = tx + tw / 2, ty + th / 2
            return x <= across <= x + w and y <= down <= y + h

        for area in (window_area(window), window.get("rect")):
            if inside(area, found):
                return found
            for target in targets_of(self.session, [selector]):
                if inside(area, target):
                    return target
        return found

    def focused_window(self, app):
        """The single active window of this app and its content bounds."""
        active = [w for w in self.session.windows(app) if w.get("app_id") == app
                  and w.get("active") and w.get("window")]
        area = window_area(active[0]) if len(active) == 1 else None
        if not area:
            raise Failed(f"expected one focused window of {app}")
        return active[0], tuple(area)

    @staticmethod
    def targets_inside(area, targets):
        left, top, width, height = area
        shown = []
        for target in targets:
            if is_chrome(target) or not drawn(target):
                continue
            x, y, w, h = part_to_press(target["name"], target)
            if left <= x + w / 2 < left + width and top <= y + h / 2 < top + height:
                shown.append(target)
        return shown

    def live_root(self, app, root, workspace, operations):
        """Read the running peer and its document actions from the same catalogue.
        The package alias also publishes root actions, including when a window is closed."""
        peer, rows = real_apps.live_listing(self.session, app, workspace)
        try:
            bound = {}
            for op in operations:
                # The package alias is legitimate. A competing document offering
                # this root operation would make the active window ambiguous.
                offered = [r for r in rows if r.get("app_id") == app and address(r)
                           and address(r)[1] == op and address(r)[0] != "tl:" + app]
                hits = [r for r in offered if address(r)[0] == root]
                if op != "read" and len(offered) != 1:
                    raise Failed(f"ambiguous {op} for {app}")
                if (len(hits) != 1 or not peer or hits[0].get("provider") != peer
                        or hits[0].get("resource", {}).get("id") != root):
                    raise Failed(f"expected one live {op} on {root}")
                bound[op] = hits[0]
        except (KeyError, AttributeError, TypeError, ValueError) as error:
            raise Failed(f"invalid live listing for {app}") from error
        return peer, bound

    def files_window(self):
        windows = [w for w in self.session.windows(FILES_APP) if w.get("app_id") == FILES_APP]
        if len(windows) != 1:
            raise Failed("expected one Files window")
        window, = windows
        workspace = window_workspace(self.session, window)
        if (not window["active"] or "resource" not in window or window["resource"] not in (None, FILES_ROOT)
                or (self.files_instance and self.files_instance[:3] !=
                    (window["window"], window["tab"], workspace))):
            raise Failed("the Files window changed or lost focus")
        return dict(window, workspace_id=workspace)

    def files_action(self, operation):
        window = self.files_window()
        workspace = window["workspace_id"]
        peer, rows = self.live_root(FILES_APP, FILES_ROOT, workspace, [operation])
        instance = (window["window"], window["tab"], workspace, peer)
        if self.files_instance not in (None, instance) or held_workspace(self.session) != workspace:
            raise Failed("the Files workspace or provider changed")
        self.files_instance = instance
        self.files_window()
        row = rows[operation]
        signature = {"key_on": [("focused", "text", True), ("key", "text", True)],
                     "open_entry": [("path", "text", True)],
                     "go": [("place", "text", True), ("carrying", "boolean", False)],
                     "selected_entries": [], "clipboard_status": []}.get(operation)
        if signature is not None:
            params = row["action"].get("params")
            if (not isinstance(params, list) or len(params) != len(signature)
                    or any(not isinstance(p, dict) or p.get("name") != name
                           or p.get("ty") != ty or p.get("required", False) is not required
                           for (name, ty, required), p in zip(signature, params))):
                raise Failed(f"unexpected Files parameters for {operation}")
        return row

    def files_call(self, operation, args=None):
        row = self.files_action(operation)
        request = real_apps.invocation(row["provider"], *address(row), args, 10000)
        output = checked_output(self.session, request, operation)
        self.files_window()
        if held_workspace(self.session) != self.files_instance[2]:
            raise Failed("the Files workspace changed during the call")
        return output

    def op_files_shown(self, value):
        """Check one frame of the opened client. The desktop listing also includes Files
        and shell controls, so it alone cannot establish what this viewer shows."""
        app = value["app"]
        if self.opening_file != app or not self.file_handler or not self.files_instance:
            raise Failed("no matching Files viewer")
        window = self.file_destination(app)
        workspace = self.files_instance[2]
        if not window or self.file_handler != (app, window["window"], window["tab"], workspace):
            raise Failed("the Files viewer changed")
        controls, _ = client_targets(self.session, dict(window, workspace_id=workspace))
        names = [t["name"] for t in self.targets_inside(window["surface"]["geometry"], controls)]
        if (any(name not in names for name in value["see"])
                or any(name in names for name in value.get("absent", []))
                or any(names.count(name) != 1 for name in value.get("once", []))):
            raise Failed("the opened Files viewer did not show the expected controls")

    def op_files_here(self, folder):
        """Read the single session the author sees and the folder its list stands in."""
        output = self.files_call("read", {"field": "sessions"})
        value = output.get("value")
        sessions = at_path(value, "fields.sessions")
        if (at_path(value, "item") != FILES_ROOT or not isinstance(sessions, dict)
                or type(sessions.get("count")) is not int or sessions["count"] != 1
                or not isinstance(sessions.get("items"), list) or len(sessions["items"]) != 1
                or "next" in sessions or at_path(sessions, "items.0.fields.here") != folder):
            raise Failed(f"Files is not listing the expected folder {folder!r}")
        return {"folder": folder, "instance": self.files_instance, "resource": FILES_ROOT}

    def op_files_row(self, value):
        """One pointer gesture in the live workspace list. Activating a file opens
        it directly, so an extra Enter can reach the destination instead."""
        path = value["path"]
        if any(part in ("", ".", "..") for part in path.split("/")):
            raise Failed("expected a workspace-relative entry")
        folder, _, name = path.rpartition("/")
        operation = "go" if value.get("folder") else "open_entry"
        identity = FILES_ROOT + ID_SEP + operation
        self.op_files_here(folder)
        app = value.get("opens")
        if app and self.session.windows(app):
            raise Failed(f"{app} was already open before pressing {name}")

        def verify():
            self.op_files_here(folder)
            self.files_action(operation)
            if app and self.session.windows(app):
                raise Failed(f"{app} appeared before pressing {name}")

        result = press_live_row(self.session, self.files_window, name, identity,
                                FILES_ROOT + ID_SEP + "touch_entry", verify, value.get("menu"))
        self.opening_file = app
        self.file_handler = None
        self.file_press = result["pressed_at"]
        return {**result, "path": path, "provider": self.files_instance[3],
                "workspace": self.files_instance[2]}

    def op_files_view(self, value) -> dict:
        """Files keeps its view switch in the bar or in View options.
        Paste is always the menu row. The button itself may be folded."""
        overflow = {"key": "nav-more-open:content"}
        menu = "View options"
        pressed = []

        def find(selectors, in_menu=False):
            marker = "Sort by name"
            area = window_area(self.files_window())
            if not area:
                raise Failed("Files has no content bounds")
            targets = targets_of(self.session, [*selectors, marker] if in_menu else selectors)
            listed = self.targets_inside(area, targets)
            if in_menu and not any(matches(t, marker) and t.get("pressable") for t in listed):
                return None
            for selector in selectors:
                hits = [t for t in listed if matches(t, selector) and t.get("pressable")]
                if len(hits) > 1:
                    raise Failed(f"ambiguous Files control {selector!r}")
                if hits:
                    return selector, hits[0]
            return None

        def tap(selectors, in_menu=False):
            selector, target = until_shown(f"Files to show {selectors}",
                                           lambda: find(selectors, in_menu))
            x, y, w, h = part_to_press(selector, target)
            if find(selectors, in_menu) != (selector, target):
                raise Failed(f"the Files control {selector!r} changed before the press")
            self.files_window()
            if self.session.click_at(x + w / 2, y + h / 2) != {"ok": {}}:
                raise Failed(f"press on {selector!r} was not acknowledged")
            pressed.append(selector)
            return selector

        route = tap([menu, overflow] if value == "Paste" else [value, menu, overflow])
        if route == value:
            until_shown(f"Files to select {value}", lambda: (hit := find([value]))
                        and hit[1].get("selected"))
        else:
            if route == overflow:
                tap([menu])
            # A closed overflow lists its hidden commands too. Wait for the
            # open menu, then its actual row, each time the walk chooses.
            tap([value], in_menu=True)
            until_shown("the Files view menu to close", lambda: not find(["Sort by name"]))
        return {"pressed": pressed}

    def window_button(self, name):
        """Read the same client surface the compositor will check at pointer dispatch."""
        window, area = self.focused_window(self.v["id"])
        surface = window.get("surface") or {}
        if (not self.window or not self.window.get("active") or not window.get("tab")
                or any(window.get(k) != self.window.get(k)
                       for k in ("app_id", "window", "tab", "workspace"))
                or surface.get("mapped") is not True or not intersection(surface.get("geometry"))
                or surface.get("clip") is not None or surface.get("covered_by")):
            raise Failed("the edited window changed or is no longer visible")
        return self.client_button(window, area, [name])

    def client_button(self, window, area, selectors):
        """Bind a visible button and its click point to the same client listing."""
        workspace = window_workspace(self.session, window)
        offered, guard = client_targets(self.session, dict(window, workspace_id=workspace))
        inside = self.targets_inside(area, offered)
        for name in selectors:
            buttons = [t for t in inside if matches(t, name)]
            if buttons:
                break
        else:
            return None
        if len(buttons) != 1:
            raise Failed(f"ambiguous button {name!r} in the edited window")
        button, = buttons
        identity = button.get("identity") or ""
        if identity.startswith("tl:") and not identity.startswith(f"tl:{self.v['id']}:"):
            raise Failed(f"another app owns the button {name!r}")
        part = intersection(area, button.get("rect"), button.get("shown"))
        if not part:
            return None
        if button["pressable"]:
            x, y, w, h = part
            guard["target"] = clear_client_point(window, offered, (x + w / 2, y + h / 2), button)
        return dict(button, shown=part, guard=guard)

    def press_control(self, selector):
        if self.chooser_app is None:
            press(self.session, selector, window=self.opened_window)
        elif press(self.session, selector, window=self.opened_window,
                   before_press=self.before_choice) != {"ok": {}}:
            raise Failed("the chooser press was not acknowledged")

    def op_press(self, value) -> dict:
        selector = pick(value, self.variant)
        if isinstance(selector, dict) and set(selector) == {"in_window"}:
            selector = selector["in_window"]
            if not isinstance(selector, str) or not selector.strip():
                raise Failed("a window press needs an exact button name")
            found = None

            def lookup():
                nonlocal found
                try:
                    current = self.window_button(selector)
                except Refused as error:
                    # A newly mapped window can precede its first client listing.
                    # Once bound, losing that listing must cancel the press.
                    if found is None and error.code == "client_not_visible":
                        return None
                    raise
                if current:
                    if found and (current.get("identity") != found.get("identity")
                                  or current["guard"]["client"] != found["guard"]["client"]):
                        raise Failed(f"the button {selector!r} was replaced")
                    found = current
                return current

            if press(self.session, selector, lookup=lookup) != {"ok": {}}:
                raise Failed(f"the press of {selector!r} was not acknowledged")
        else:
            found = self.window_control(selector)
            self.press_control(selector)
        return {"pressed": selector, "offered": found is not None, **self.identity(found)}

    def op_early_press(self, value) -> dict:
        """Open the app and press its control the moment it is on screen: what a
        person does who starts a note right after opening Notes, before the app
        has caught up. A press that is taken makes a note; a press that is lost
        leaves the notebook as it was, and the count says which."""
        wanted = value.get("controls") or [value["control"]]
        offered = [s for s in map(lambda o: alternative(o, self.variant), wanted) if s]
        if value.get("close", True):
            # Closed the way a person closes a window, then opened again: the
            # launch is a cold one, and the window left behind is theirs.
            self.close_window()
        began = time.monotonic()
        self.asking()
        self.session.open(self.v["id"])

        def shown():
            # The initial client can publish controls at its provisional size
            # before the compositor maps the buffer at the desktop size.
            window = self.window_of()
            surface = (window or {}).get("surface") or {}
            if not (window and window.get("active") and window.get("tab")
                    and surface.get("mapped") and intersection(surface.get("geometry"))):
                return None
            try:
                button = self.client_button(window, window_area(window), offered)
            except Refused as error:
                if error.code in ("client_not_visible", "client_not_at_origin"):
                    return None
                raise
            return button if button and button["pressable"] else None

        target = until_value(f"a control of {self.v['id']} on screen", shown,
                             float(value.get("deadline", 120)), 0.02)
        x, y, w, h = target["shown"]
        if click_client(self.session, target["guard"], (x + w / 2, y + h / 2)) != {"ok": {}}:
            raise Failed("the launch press was not acknowledged")
        pressed = round((time.monotonic() - began) * 1000)
        until_value(f"the window of {self.v['id']}", self.window_of, 120)
        try:
            self.session.answering(self.v["id"], 120)
        except Failed:
            pass
        return {"pressed": target.get("identity") or target["name"],
                "pressed_ms_after_launch": pressed, "rect": target["rect"]}

    #: How long `press_any` waits for one of its controls to be offered: a press
    #: just before it may have made the control — a tab's content, a page a
    #: button opened — and a person presses it once they see it, not before.
    PRESS_ANY_WITHIN = 5.0
    #: How long a `wait_for` looks for a control on screen before it opens the window's own Show
    #: sidebar: a control the column behind it keeps is found there, and one a menu opens is not.
    SHOWN_BEHIND_SIDEBAR_WITHIN = 5.0

    #: How long a step waits for the window it opened to be laid out before it looks for the
    #: places behind its sidebar: the shell answers a window before it stands, and a person
    #: presses the button once they see it.
    WINDOW_LAID_WITHIN = 5.0

    def show_sidebar_for(self, offered) -> bool:
        """Press the window's own Show sidebar once when none of `offered` is on screen and the
        window keeps its places behind that button, as a person does before they pick one: a
        window narrow enough shows one column at a time. The window is the walk's own where it
        names an app, else the one the step's `open` answered. Answers whether it pressed it."""
        if any(named_in(targets_of(self.session, offered), selector) for selector in offered):
            return False
        names = [selector for selector in offered if isinstance(selector, str)]
        if not names:
            return False
        window = self.window_for_sidebar()
        if window is None or window.get("rect") is None:
            self.note_sidebar_failure(window)
            return False
        pressed = show_sidebar(self.session, window, names[0])
        if not pressed:
            self.note_sidebar_failure(window)
        return pressed

    def window_for_sidebar(self) -> dict | None:
        """The window whose sidebar a step's wait or press opens: the walk's own window where it
        names an app, else the window the step's `open` answered, laid out by the shell."""
        window = self.window_of()
        row = window if window is not None else self.opened_window
        if row is None:
            return None
        if row.get("rect") is not None:
            return row
        ident = row.get("app_id") or self.v.get("id")
        if not ident:
            return None

        def laid():
            # Read again every time: the row an open answered can come before the shell laid the
            # window out, and the next answer says where it stands.
            found = next((w for w in self.session.windows(ident) if w.get("app_id") == ident),
                         None)
            return found if found is not None and found.get("rect") is not None else None

        try:
            return until_value(f"the window of {ident} to be laid out", laid,
                               self.WINDOW_LAID_WITHIN, 0.02)
        except Failed:
            return None

    def note_sidebar_failure(self, window: dict | None) -> None:
        """Keep what the window held when a control stood behind its sidebar and no button to
        open it was found: the failed step's record says which window was looked at and what
        stood inside it, so a missing button is told from a press gone wrong."""
        rect = (window or {}).get("rect")
        inside = []
        sidebar = []
        try:
            listed = targets_of(self.session)
        except Failed:
            listed = []
        for target in listed:
            name = str(target.get("name") or "")
            if "sidebar" in name.lower():
                sidebar.append({"name": target.get("name"),
                                "identity": target.get("identity"),
                                "rect": target.get("rect")})
            found = target.get("rect")
            if rect is None or not found or len(found) != 4:
                continue
            x, y, w, h = (float(v) for v in rect)
            tx, ty, tw, th = (float(v) for v in found)
            if tx >= x and ty >= y and tx + tw <= x + w and ty + th <= y + h:
                inside.append({"name": target.get("name"),
                               "identity": target.get("identity"),
                               "rect": found})
        self.sidebar_failure = {
            "window": window,
            "opened": self.opened_window,
            "window_of": self.window_of(),
            "inside": inside[:60],
            "sidebar_controls": sidebar,
        }

    def op_press_for_new_field(self, value) -> dict:
        """Wait for the editor to switch resources even when both fields look identical."""
        field = value["field"]

        def visible_id():
            target = named_in(targets_of(self.session, [field]), field)
            if target and drawn(target):
                return target.get("identity")

        previous = visible_id()
        self.press_control(value["control"])

        def changed():
            current = visible_id()
            return current and current != previous

        until_shown(f"a new {field} after pressing {value['control']}", changed,
                    self.CLICK_ANY_WITHIN, 0.05)
        return {"pressed": value["control"], "field": field}

    def op_press_any(self, value) -> dict:
        """Press the first of `selectors` the version offers, and say which: a
        step whose control one version draws and the other does not. A control
        the press before it made is waited for as a person waits to see it.
        Finding none is the finding, and the walk goes on."""
        offered = [s for s in map(lambda o: alternative(o, self.variant), value) if s]

        def first_offered():
            listed = targets_of(self.session, offered)
            for selector in offered:
                found = named_in(listed, selector)
                # A heading or a sentence is named where it stands, and a press on it lands
                # beside: only a control that answers a press is pressed.
                if found is not None and found.get("pressable", True):
                    return selector, found
            return None

        try:
            selector, found = until_shown(f"a control of {offered}", first_offered,
                                          self.PRESS_ANY_WITHIN, 0.05)
        except Failed:
            # A narrow window keeps its places behind its own Show sidebar: a person opens it
            # before picking one, and the look after it finds the control that was behind it.
            if not self.show_sidebar_for(offered):
                return {"pressed": None, "offered_none": offered}
            try:
                selector, found = until_shown(f"a control of {offered}", first_offered,
                                              self.PRESS_ANY_WITHIN, 0.05)
            except Failed:
                return {"pressed": None, "offered_none": offered}
        self.press_control(selector)
        return {"pressed": selector, **self.identity(found)}

    def op_offered(self, value) -> dict:
        """Which of `selectors` the version offers now, without pressing one."""
        offered = [s for s in map(lambda o: alternative(o, self.variant), value) if s]
        listed = targets_of(self.session, offered)
        for selector in offered:
            found = named_in(listed, selector)
            if found is not None:
                return {"offered": selector, **self.identity(found)}
        return {"offered": None, "offered_none": offered}

    def op_hover(self, value) -> dict:
        selector = pick(value, self.variant)
        found = hover(self.session, selector)
        return {"rested_on": selector, **self.identity(found)}

    def op_point(self, value) -> dict:
        """Rest the pointer at a place of the window, `[x, y]`: what a person
        does to bring out the controls a surface hides until the pointer is over
        it. The point is recorded, so a step that found no control there says
        where the pointer was waiting."""
        x, y = value
        self.session.control({"op": "pointer_move", "x": float(x), "y": float(y)})
        return {"point": [x, y]}

    def op_click(self, value) -> dict:
        """Press at the middle of the control `selector` names: a field, or a
        control whose own press the walk cannot address by name. One past the
        window's edge is wheeled into it first, as a person reaches it."""
        selector = pick(value, self.variant)
        target = until_shown(
            f"the control {selector!r}", lambda: self.window_control(selector))
        target = into_view(self.session, selector, self.window_of(), target)
        x, y, w, h = part_to_press(selector, target)
        self.session.click_at(x + w / 2, y + h / 2)
        return {"clicked": selector, "rect": target["rect"], **self.identity(target)}

    def op_increase(self, value) -> dict:
        """Press the plus at the right end of a named number input."""
        selector = pick(value, self.variant)
        target = until_shown(
            f"the number input {selector!r}", lambda: self.window_control(selector))
        target = into_view(self.session, selector, self.window_of(), target)
        x, y, w, h = part_to_press(selector, target)
        if w < 2 * h or h <= 0:
            raise Failed(f"no room for steppers in {selector!r}")
        self.session.click_at(x + w - h / 2, y + h / 2)
        return {"increased": selector, "rect": target["rect"], **self.identity(target)}

    def op_click_any(self, value) -> dict:
        """Click the first of `selectors` the version offers, and say which: a
        field takes the keyboard from a click where its action does not. A
        control a window holds but does not show — a menu's items while its menu
        is closed — stands nowhere, and is not one to click. One past the
        window's edge is wheeled into it first, as a person reaches it. A field the
        press before it opens is waited for as a person waits for it to show, up to
        `CLICK_ANY_WITHIN` seconds."""
        offered = [s for s in map(lambda o: alternative(o, self.variant), value) if s]

        def first_drawn():
            listed = targets_of(self.session, offered)
            for selector in offered:
                target = named_in(listed, selector)
                if target is not None and drawn(target):
                    return selector, target
            return None

        try:
            selector, target = until_shown(
                f"any of {offered}", first_drawn, self.CLICK_ANY_WITHIN, 0.05)
        except Failed:
            return {"clicked": None, "offered_none": offered}
        target = into_view(self.session, selector, self.window_of(), target)
        x, y, w, h = part_to_press(selector, target)
        self.session.click_at(x + w / 2, y + h / 2)
        return {"clicked": selector, "rect": target["rect"], **self.identity(target)}

    #: How long `click_any` waits for one of its controls to show.
    CLICK_ANY_WITHIN = 5.0

    def op_select_row(self, value) -> dict:
        """Press the row `name` in the app window's own sidebar, where a person
        picks the note their window turns to."""
        name = pick(value, self.variant)
        window = self.window_of()
        show_sidebar(self.session, window, name)
        target = until_shown(f"the row {name!r} in the window",
                             lambda: row_of(self.session, self.window_of(), name), 30)
        x, y, w, h = target["rect"]
        self.session.click_at(x + w / 2, y + h / 2)
        return {"selected_row": name, "rect": target["rect"]}

    def op_row_menu(self, value) -> dict:
        """Open the menu of the row `name` in the app window's own sidebar, the
        way a person opens it: a second-button press on the row."""
        name = pick(value, self.variant)
        window = self.window_of()
        show_sidebar(self.session, window, name)
        target = until_shown(f"the row {name!r} in the window",
                             lambda: row_of(self.session, self.window_of(), name), 30)
        x, y, w, h = target["rect"]
        self.session.right_click_at(x + w / 2, y + h / 2)
        return {"menu_of_row": name, "rect": target["rect"]}

    def op_right_click(self, value) -> dict:
        """A second-button press where the control `selector` names is drawn: a
        row's or an area's own menu, opened the way a person opens it."""
        selector = pick(value, self.variant)
        target = until_shown(
            f"the control {selector!r}", lambda: self.window_control(selector))
        x, y, w, h = target["rect"]
        # A row is laid out as wide as its list's content and cut by the column that holds it:
        # its rect reaches past what the window draws of it, so the press goes just in from its
        # leading edge, where the person reads the row, never into the pane beside it.
        self.session.right_click_at(x + min(w / 2, 48.0), y + h / 2)
        return {"right_clicked": selector, "rect": target["rect"]}

    def op_drag(self, value) -> dict:
        """Drag from one point of the window to another, as a person marks a passage: a press,
        moves along the way, and the release. `{"reading": n}` drags across line `n` of the
        window's reading page instead, where its text is drawn, and `{"window": [[fx, fy],
        [fx, fy]]}` names the points as fractions of the window's rect, so a drag on a grid
        lands where the person means whatever the window's size. A list of points is a stroke
        through each of them."""
        if isinstance(value, dict) and "window" in value:
            window = self.window_of() or {}
            rect = window.get("rect")
            if not rect:
                raise Failed("the app has no window to drag in")
            x, y, w, h = rect
            (fx0, fy0), (fx1, fy1) = value["window"]
            start = [x + fx0 * w, y + fy0 * h]
            end = [x + fx1 * w, y + fy1 * h]
        elif isinstance(value, dict) and "reading" in value:
            window = self.window_of() or {}
            rect = window.get("rect")
            if not rect:
                raise Failed("no window to mark a passage in")
            x, y, w, h = rect
            side = min(320.0, w * 0.28)
            lines = value["reading"]
            # One line, or the first and last of a passage crossing several.
            first, last = (lines, lines) if not isinstance(lines, list) else (lines[0], lines[-1])
            left = x + side + 24.0
            # The reading page publishes each block it shows with where it stands: the lines a
            # person marks are those nodes, never a formula the page's own layout outgrows. The
            # page itself is the node that says its blocks' words, one to a line.
            listed = self.session.targets()
            area = next(
                (target for target in listed
                 if target.get("rect") and len(target.get("name") or "") > 0
                 and "\n" in target["name"]),
                None,
            )
            blocks = []
            if area is not None:
                ax, ay, aw, ah = area["rect"]
                blocks = sorted(
                    (target for target in listed
                     if target.get("rect") and target.get("name")
                     and target["name"] in area["name"].splitlines()
                     and target["rect"][0] >= ax - 1.0
                     and target["rect"][1] >= ay - 1.0
                     and target["rect"][1] + target["rect"][3] <= ay + ah + 1.0),
                    key=lambda target: target["rect"][1],
                )
            if blocks:
                def line(at, end=False):
                    bx, by, bw, bh = blocks[min(max(int(at), 1), len(blocks)) - 1]["rect"]
                    dx = min(150.0, bw * 0.75) if end else min(8.0, bw * 0.15)
                    return [bx + dx, by + bh / 2.0]
                start, end = line(first), line(last, end=True)
            else:
                start = [left, y + 156.0 + float(first) * 26.0]
                end = [left + min(360.0, w - side - 80.0), y + 156.0 + float(last) * 26.0]
        elif isinstance(value, list):
            # A stroke through the window's points, `[[x, y], [x, y], ...]`, as a brush moves.
            start, end = value[0], value[-1]
        else:
            start, end = value["from"], value["to"]
        path = value if isinstance(value, list) else [start, end]
        self.session.control({"op": "pointer_move", "x": float(start[0]), "y": float(start[1])})
        self.session.control({"op": "pointer_button", "pressed": True, "button": "left"})
        for a, b in zip(path, path[1:]):
            for step in range(1, 7):
                x = a[0] + (b[0] - a[0]) * step / 6
                y = a[1] + (b[1] - a[1]) * step / 6
                self.session.control({"op": "pointer_move", "x": float(x), "y": float(y)})
        self.session.control({"op": "pointer_button", "pressed": False, "button": "left"})
        return {"dragged": path}

    def op_reading(self, _value) -> dict:
        """The rectangle the window's reading page is drawn in, so a step can mark a passage
        across a line of it: the window's content, beside the sidebar and under the bar."""
        window = self.window_of() or {}
        rect = window.get("rect")
        if not rect:
            raise Failed("no window to read in")
        x, y, w, h = rect
        return {"reading": [x + min(320.0, w * 0.28), y + 120.0, x + w - 40.0, y + h - 120.0]}

    def op_right_click_at(self, value) -> dict:
        """A second-button press at a point of the window, for the menu empty
        space offers and nothing names: `[x, y]`, as the step file writes it."""
        x, y = value
        self.session.right_click_at(float(x), float(y))
        return {"right_clicked_at": [x, y]}

    def op_click_at(self, value) -> dict:
        """A first-button press at a point, for what a person presses that no
        control names: the wallpaper beside a card, which puts a surface away,
        `[x, y]` as the step file writes it."""
        x, y = value
        self.session.click_at(float(x), float(y))
        return {"clicked_at": [x, y]}

    def op_context_menu(self, value) -> dict:
        """Open the menu the control `selector` names shows, without a point:
        the same menu a right press opens, addressed by what the control is."""
        selector = pick(value, self.variant)
        press(self.session, selector, verb="show-context-menu")
        return {"context_menu": selector}

    def op_type(self, value) -> dict:
        text = pick(value, self.variant)
        self.session.type(text)
        return {"typed": text}

    def op_key(self, value) -> dict:
        self.session.key(pick(value, self.variant) if isinstance(value, dict) else value)
        return {"key": value}

    def op_chord(self, value) -> dict:
        """Keys held while another is typed: `["Control", "n"]`, or
        `["Control", "Shift", "n"]` for a chord of more than one modifier."""
        *modifiers, key = value
        for modifier in modifiers:
            self.session.control({"op": "key_down", "key": modifier})
        try:
            self.session.key(key)
        finally:
            for modifier in reversed(modifiers):
                self.session.control({"op": "key_up", "key": modifier})
        return {"chord": "+".join(value)}

    def op_invoke(self, value) -> dict:
        """Call an action by its address: the app's own verb, for a step the app
        offers no control for. The answer is recorded, a refusal does not end
        the walk — a person who cannot do it from the app cannot do it here
        either, and that is the finding."""
        provider, resource, action = value[0], value[1], value[2]
        args = value[3] if len(value) > 3 else None
        invoked = f"{provider} {resource}#{action}"
        try:
            answer = self.session.invoke(provider, resource, action, args)
        except Failed as error:
            return {"invoked": invoked, "refused": str(error)}
        try:
            return {"invoked": invoked, "value": value_of(answer)}
        except Failed:
            return {"invoked": invoked}

    def op_holds(self, value) -> dict:
        """What the app says it keeps, read back through its own reads: the
        words named (`["Hello team"]`) must be in one of the reads the app
        publishes, so what the person made is proved from the app's own state
        and not only from what its window draws. An app reads its parts apart —
        a tracker's issues beside its record — so every read it offers is
        tried, and the one that held them is kept.

        What the person did last may still be on its way: a key the window holds behind an
        answer the app has not given yet, while the field already shows the words it will put
        down. So each record the reads name is held, as a view holds what it shows, at the
        revision read before the reads were asked; the reads are asked again each time one of
        those records answers at another revision, and that record is held again there. The
        step's patience (`STEP_WITHIN`) only bounds a wait for a change that never comes."""
        wanted = [pick(word, self.variant) for word in value]
        app = self.v["id"]
        reads = [row for row in self.session.actions(app=app)
                 if row.get("app_id") == app
                 and address(row) is not None and address(row)[1] == "read"]
        if not reads:
            raise Failed(f"{app} publishes no read to ask")
        workspace = held_workspace(self.session)
        if not workspace:
            raise Failed(f"no workspace is in front to read {app}'s records in")
        revisions: dict[str, str] = {}
        holding: dict[str, real_apps.HeldRead] = {}
        answers: queue.Queue = queue.Queue()
        end = time.monotonic() + patience(STEP_WITHIN)

        def hold(record_id: str) -> None:
            wait_ms = max(1, min(HELD_READ_MS, round((end - time.monotonic()) * 1000)))
            line = self.session.hold_record(workspace, app, record_id, revisions[record_id],
                                            wait_ms)
            holding[record_id] = line

            def answered() -> None:
                try:
                    answers.put((record_id, line.answer()))
                except Exception as error:  # noqa: BLE001 - the step fails with its cause
                    answers.put((record_id, error))

            threading.Thread(target=answered, daemon=True).start()

        def held() -> tuple[str | None, dict[str, str]]:
            # Every record a read names is held at a revision read before that read was asked:
            # a read naming one not held yet is asked again once it is.
            while True:
                tried: dict[str, str] = {}
                named: set[str] = set()
                for row in reads:
                    resource = address(row)[0]
                    named |= records_named(app, resource)
                    try:
                        read = value_of(self.session.invoke_row(row))
                    except Failed as error:
                        tried[resource] = str(error)[:160]
                        continue
                    named |= records_named(app, read)
                    missing = held_in(read, wanted)
                    if not missing:
                        return resource, tried
                    tried[resource] = f"does not hold {missing}"
                if named <= revisions.keys():
                    return None, tried
                if time.monotonic() >= end:
                    raise Failed(f"no read of {app} holds {wanted} within "
                                 f"{patience(STEP_WITHIN):g} s, and each time they were asked "
                                 f"they named records not yet read: {sorted(revisions)}")
                for record_id in sorted(named - revisions.keys()):
                    revisions[record_id] = self.session.record(workspace, app,
                                                               record_id)["revision"]

        changes = 0
        try:
            read_at, tried = held()
            if read_at is None and not revisions:
                raise Failed(f"no read of {app} holds {wanted}, and none names a record of "
                             f"{app}'s to wait on for a change: its reads said: {tried}")
            while read_at is None:
                for waiting in sorted(revisions.keys() - holding.keys()):
                    hold(waiting)
                try:
                    record_id, reading = answers.get(timeout=max(end - time.monotonic(), 0))
                except queue.Empty:
                    raise Failed(f"no read of {app} holds {wanted} within {patience(STEP_WITHIN):g} s: "
                                 f"{changes} changes to its records came, and after the last "
                                 f"its reads said: {tried}") from None
                holding.pop(record_id).close()
                if isinstance(reading, Exception):
                    raise Failed(f"the held read of {app}'s record {record_id!r} failed: "
                                 f"{reading}")
                if reading["revision"] != revisions[record_id]:
                    changes += 1
                    revisions[record_id] = reading["revision"]
                    read_at, tried = held()
        finally:
            for held_read in holding.values():
                held_read.close()
        return {"holds": wanted, "read_at": read_at, "changes": changes}

    def op_notes(self, _value) -> dict:
        """How many notes the app holds now, read back through its own read;
        what the read answered is kept where it does not count as notes, so the
        reading can be seen rather than guessed."""
        try:
            read = read_back(self.session, self.v["id"])
        except Failed as error:
            try:
                listed = self.actions()
            except Failed:
                listed = None
            return {"notes": None, "read_failed": str(error), "actions": listed}
        count = notes_held(read)
        found = {"notes": count}
        if count is None:
            found["read"] = {key: (list(value) if isinstance(value, dict) else type(value).__name__)
                             for key, value in (read or {}).items()} \
                if isinstance(read, dict) else str(read)[:1000]
        return found

    def op_says(self, value) -> dict:
        """What a screen reader hears: `text` held by a name, a description or a value of
        anything the shell's parts or an open app's window publishes, a field's typed words
        included. A window says what it holds on its next frame, so a word the typing just
        reached is waited for as a person waits to hear it; the step fails where nothing ever
        says it."""
        def heard():
            said = self.session.control({"op": "says", "text": value})
            says = (said.get("answer") or {}).get("says")
            if says is None:
                raise Failed(f"the session does not answer what it says: {said}")
            return says or None
        try:
            until_shown(f"something on screen to say {value!r}", heard)
        except Failed:
            raise Failed(f"nothing on screen says {value!r}") from None
        return {"says": value}

    def op_wait_for(self, value) -> dict:
        """Wait for what a person waits for before going on: a control of the
        app's, its window, the actions it publishes, a note it holds, or the
        title its window wears (the note it shows). `{"actions": {"app": ...}}`
        waits on another app's actions, named by its id: a window restored
        beside this walk's app is alive only when that app publishes them."""
        if value == "window":
            until_value(f"the window of {self.v['id']}", self.window_of, 120)
            return {"window": True}
        if value == "actions" or (isinstance(value, dict) and "actions" in value):
            named = value["actions"] if isinstance(value, dict) else self.v["id"]
            if isinstance(named, dict):
                app, within = named["app"], float(named.get("within", 120))
            else:
                app, within = named, 120.0
            # The app is ready when it publishes what it can do: a window that
            # is drawn for a client still connecting publishes nothing. The
            # launcher's row for the app (`app.<id>#open`) is the system's, listed
            # before the app runs at all, so it is no action the app publishes.
            def listed():
                return [a for a in self.session.actions(app=app)
                        if a.get("app_id") == app and address(a)
                        and address(a)[0] != f"app.{app}"]

            return {"actions": len(until_value(
                f"{app} to publish its actions", listed, within))}
        if value == "note":
            # Waited for is the app's own read of its notes answering at all: an
            # empty notebook answers zero, which is an answer.
            def held_now():
                try:
                    count = notes_held(read_back(self.session, self.v["id"]))
                except Failed:
                    return None
                return None if count is None else {"held": count}

            return {"notes": until_value("the app to read its own notes", held_now, 30)["held"]}
        if isinstance(value, dict) and "title" in value:
            # The window names what it shows: the note open reads in the bar of
            # the desktop, where a person sees which note their window is on.
            wanted = value["title"]
            until_value(f"the window to name {wanted!r}",
                        lambda: (self.window_of() or {}).get("title") == wanted, 30)
            return {"title": wanted}
        if isinstance(value, dict) and "shown" in value:
            # A control the window draws: a menu's item stands nowhere until its
            # menu opens, and a press aimed at it before then lands on nothing.
            wanted = value["shown"]

            def shown() -> dict | None:
                found = control(self.session, wanted)
                return found if found is not None and drawn(found) else None

            # A background job's result appears in place. Opening the sidebar
            # cannot reveal it and can hide the progress we want to observe.
            if "within" in value:
                target = until_shown(f"the control {wanted!r} to be drawn", shown,
                                     float(value["within"]))
                return {"shown": wanted, **self.identity(target)}
            try:
                target = until_shown(f"the control {wanted!r} to be drawn", shown,
                                     self.SHOWN_BEHIND_SIDEBAR_WITHIN)
            except Failed:
                # A narrow window keeps its places behind its own Show sidebar: a person opens it
                # before they look for one, and the wait goes on with the column it opened.
                if not self.show_sidebar_for([wanted]):
                    raise
                target = until_shown(f"the control {wanted!r} to be drawn", shown, 25)
            return {"shown": wanted, **self.identity(target)}
        selector = pick(value, self.variant)
        target = until_shown(f"the control {selector!r}", lambda: control(self.session, selector), 30)
        return {"control": selector, **self.identity(target)}

    def op_tree(self, value) -> dict:
        """What a person sees of the notes' tree: `{"rows": [...]}` that each of
        them is a row the window draws, all at one leading edge (rows at the top
        of the tree), and `{"under": [child, parent]}` that a row of the child's
        words stands indented under the parent's — the note an action made under
        the note it was made in. A row that is not drawn is the finding: the app
        may hold what its window does not show."""
        def row(name: str) -> dict:
            return until_shown(
                f"the row {name!r} in the window",
                lambda: row_of(self.session, self.window_of(), name), 30)

        if "under" in value:
            child_name, parent_name = value["under"]
            parent = row(parent_name)
            px, py, _pw, _ph = parent["rect"]

            def under() -> dict | None:
                # The child's words may name other notes too: the row sought is
                # the one drawn under the parent — deeper in the tree's own
                # levels, where the window publishes them, and the row the
                # parent's own leading edge does not reach where it does not.
                parent_level = parent.get("level")

                def below(target: dict) -> bool:
                    if target["rect"][1] <= py or target["rect"][0] >= px + 320.0:
                        return False
                    level = target.get("level")
                    if parent_level is not None and level is not None:
                        return level > parent_level
                    return target["rect"][0] > px

                drawn_under = [
                    target
                    for target in targets_of(self.session, [child_name])
                    if target.get("name") == child_name
                    and drawn(target)
                    and below(target)
                ]
                return min(drawn_under, key=lambda target: target["rect"][1]) if drawn_under else None

            child = until_shown(
                f"the row {child_name!r} under {parent_name!r}", under, 30)
            return {"under": value["under"], "child": child["rect"], "parent": parent["rect"]}
        rows = [row(name) for name in value["rows"]]
        lefts = sorted({round(found["rect"][0]) for found in rows})
        if len(lefts) != 1:
            raise Failed(
                f"the rows {value['rows']!r} are not drawn at one leading edge: "
                f"{[(found.get('name'), found['rect']) for found in rows]}")
        return {"rows": value["rows"], "left": lefts[0], "rects": [found["rect"] for found in rows]}

    def op_form(self, value) -> dict:
        """Answer the form the window shows, as a person does: `{"field": "Tag", "text":
        "travel"}` clicks the field the form asks for and types into it, and `{"submit":
        "Tag"}` presses the button that takes the answer, at the foot of the sheet, under the
        field the same words name."""
        answered = {}
        if "field" in value:
            name = value["field"]
            target = until_shown(
                f"the form's field {name!r}", lambda: control(self.session, name), 30)
            x, y, w, h = target["rect"]
            self.session.click_at(x + w / 2, y + h / 2)
            self.session.type(pick(value["text"], self.variant))
            answered["field"] = {"name": name, "typed": value["text"]}
        if "submit" in value:
            name = value["submit"]
            def button():
                found = [t for t in targets_of(self.session, [name])
                         if t.get("name") == name]
                return max(found, key=lambda t: t["rect"][1]) if found else None

            target = until_shown(f"the form's submit {name!r}", button, 30)
            x, y, w, h = target["rect"]
            self.session.click_at(x + w / 2, y + h / 2)
            answered["submit"] = {"name": name, "rect": target["rect"]}
        return answered

    def op_search(self, value) -> dict:
        """Find a note the way a person does: the system's search, opened on the
        words of the note's title. Its rows are the desktop's own answer, from
        every app that publishes a search for what it holds — the shell's own
        offers ("Search the web for …") name the words without finding them,
        so they do not count as a found note."""
        query = pick(value, self.variant)
        self.session.invoke(SHELL, SHELL_RESOURCE, "search", {"query": query})
        last: dict = {}

        def found():
            answer = self.session.search_rows()
            last.clear()
            last.update(answer)
            if answer.get("query") != query or answer.get("searching"):
                return None
            hits = [row.get("title") or "" for row in answer.get("rows") or []
                    if query in (row.get("title") or "")
                    and not (row.get("title") or "").startswith(
                        ("Search the web for", "Send to Assistant"))]
            return hits or None

        try:
            hits = until_shown(f"the search for {query!r} to find it", found, 45)
        except Failed as error:
            # What the search showed instead is what says why: no row, another app's, or still
            # filling in.
            shown = [row.get("title") for row in last.get("rows") or []]
            raise Failed(f"{error}; it showed {shown} for {last.get('query')!r}"
                         f"{' (still searching)' if last.get('searching') else ''}") from error
        return {"query": query, "rows": hits}

    def op_actions(self, value) -> dict:
        """The actions the app publishes for `value`, as the desktop lists them:
        what a person can reach from the palette, whatever the app's window
        draws. A verb with no control is still a verb here."""
        query = pick(value, self.variant)
        return {"actions": [a for a in self.actions(only_app=True)
                            if query.lower() in str(a.get("title", "")).lower()
                            or query.lower() in str(a.get("operation", "")).lower()]}

    def op_targets(self, _value) -> dict:
        """What the desktop offers now, kept as evidence: the controls this
        version draws, by name and by what each does. A step that ends on this op
        hands that look to its own end, which does not ask for the same controls
        again."""
        listed = self.targets()
        if self.device is None:
            self.listed = listed
        return {"targets": len(listed),
                "app_controls": [t for t in listed
                                 if (t.get("identity") and ID_SEP in t["identity"])]}

    def op_questions(self, _value) -> dict:
        """What is asking the person now: a file chooser, a sheet: the calls
        that wait for their yes, each as the person reads it."""
        return {"questions": [{
            "handle": row.get("id"),
            "app": row.get("action") or "",
            "kind": "asks for files" if (row.get("asked") or {}).get("files") else "asks",
            "label": (row.get("asked") or {}).get("words")
            or (row.get("by") or {}).get("name") or "",
        } for row in self.waiting_asks()]}

    def invocations(self, workspace: str, *, launch=False) -> list:
        """A refused or malformed read cannot establish that a question went away."""
        try:
            ask = self.session.launch_read if launch else self.session.control
            reading = record(ask, workspace, INVOCATIONS_APP, "")
        except (KeyError, TypeError, json.JSONDecodeError) as error:
            raise Failed("invalid invocations reading") from error
        rows = asked_rows(reading, required=True)
        self.asks_read = (f"{workspace}'s invocations list {len(rows)} calls: "
                          + ", ".join(f"{row.get('status')}{' asked' if row.get('asked') else ''}"
                                      for row in rows[:12]))
        for row in rows:
            if (self.answered.get(row.get("id")) == "approve"
                    and row["status"] in ("failed", "cancelled", "undone")):
                raise Failed(f"answered call {row['id']} {row['status']}")
        return rows

    def waiting_asks(self, workspace: str | None = None) -> list:
        """The calls waiting for the person's answer, by default in the workspace in front."""
        workspace = workspace or held_workspace(self.session)
        if not workspace:
            return []
        return [row for row in self.invocations(workspace)
                if row.get("status") == "waiting" and row.get("asked")]

    def op_must(self, value) -> dict:
        """What a person must see now: every control the list names drawn on the
        screen, each within the step's patience (`{"see": [...], "within": 10}`, or
        the list alone). Each entry is a selector as `press` takes one, or a list
        of selectors of which one is enough — the same thing, named differently
        by the versions. One missing is the step's failure, named."""
        wanted = value.get("see") if isinstance(value, dict) else value
        deadline = patience(float(value.get("within", STEP_WITHIN)) if isinstance(value, dict) else STEP_WITHIN)
        entries = [alternative(entry, self.variant) for entry in wanted]
        entries = [entry for entry in entries if entry is not None]

        def choices_of(entry) -> list:
            return [s for s in (alternative(selector, self.variant)
                                for selector in (entry if isinstance(entry, list) else [entry]))
                    if s is not None]

        def missed(entry, listed) -> bool:
            choices = choices_of(entry)
            return not any((found := named_in(listed, selector)) is not None
                           and drawn(found) for selector in choices)

        missing: list = []
        end = time.monotonic() + deadline
        # How many times the screen was read before it showed everything, and how long the last
        # read took: what a slow `must` spent waiting for the app and what it spent reading.
        rounds, read_ms = 0, 0
        while True:
            read_began = time.monotonic()
            listed = targets_of(self.session,
                                [s for entry in entries for s in choices_of(entry)])
            missing = [entry for entry in entries if missed(entry, listed)]
            rounds += 1
            read_ms = round((time.monotonic() - read_began) * 1000)
            if not missing or time.monotonic() > end:
                break
            time.sleep(0.05)
        if missing:
            raise Failed(f"not on screen: {json.dumps(missing, ensure_ascii=False)} "
                         f"({rounds} reads, the last {read_ms} ms)")
        found = [{**self.identity(target), "selector": selector}
                 for entry in entries
                 for selector in choices_of(entry)
                 for target in [named_in(listed, selector)]
                 if target is not None]
        return {"saw": entries, "reads": rounds, "read_ms": read_ms,
                **({"identities": found} if self.discover else {})}

    def op_count(self, value) -> dict:
        """How many controls the selector in `see` is drawn as, which must be
        `is`: `{"see": "Strips", "is": 2}` — two rows of one name, a list that
        holds the same style twice, a badge whose number of rows is the finding.
        The count reads what the app shows in its window, never the system's
        chrome — a window's tab and bar are named after the record the window
        shows, so a count of that name would read them as drawings of it. A step
        that means to count the chrome too says `"include": "chrome"`. The count
        must hold within ten seconds (`within` sets another patience), so a list
        still filling in is given its time."""
        selector = pick(value["see"], self.variant)
        wanted = int(value["is"])
        include = count_include(value)
        deadline = patience(float(value.get("within", STEP_WITHIN)))

        def held() -> int:
            return sum(1 for target in counted_targets(targets_of(self.session, [selector]),
                                                      selector, include)
                       if drawn(target))

        def differs() -> int | None:
            found = held()
            return None if found == wanted else found

        left = differs()
        end = time.monotonic() + deadline
        while left is not None and time.monotonic() < end:
            time.sleep(0.05)
            left = differs()
        if left is not None:
            raise Failed(f"{selector!r} is drawn {left} time(s), not {wanted}")
        return {"count": wanted, "of": selector}

    def op_must_not(self, value) -> dict:
        """What must be gone now: a sheet closed, a banner dismissed. Each
        selector named must stop being drawn within the patience given."""
        wanted = value.get("see") if isinstance(value, dict) else value
        deadline = patience(float(value.get("within", STEP_WITHIN)) if isinstance(value, dict) else STEP_WITHIN)
        entries = [e for e in (alternative(entry, self.variant) for entry in wanted) if e]

        def still() -> list:
            listed = targets_of(self.session, entries)
            return [e for e in entries
                    if (lambda t: t is not None and drawn(t))(named_in(listed, e))]

        end = time.monotonic() + deadline
        while still() and time.monotonic() < end:
            time.sleep(0.05)
        left = still()
        if left:
            raise Failed(f"still on screen: {json.dumps(left, ensure_ascii=False)}")
        return {"gone": entries}

    def op_open(self, value) -> dict:
        """Open another app of the session build by its directory name (`files`,
        `chat`) as the workspace offers it, and wait for its window: a shell walk
        needs windows to switch between. `{"app": .., "answer": "Allow"}` answers
        the question the system asks before the app's window, as a person does
        (Mail asks to reach the network before its process starts)."""
        deadline, answer = 120.0, None
        if isinstance(value, dict):
            value, deadline, answer = value["app"], float(value.get("deadline", deadline)), value.get("answer")
        ident = value if "." in value else real_apps.app_id(value)
        began = time.monotonic()
        if answer:
            # The ask starts the launch, and the question holds its window: answering it lets
            # that one launch go on. Asking again after the answer opens a second window of the
            # same app, so the walk waits on the window this ask started.
            self.ask_to_open(ident, deadline, answer,
                             question_within=patience(self.SHOWN_BEHIND_SIDEBAR_WITHIN))
            # The window waited for is the app this op named, never the walk's own: a walk that
            # opens every app (capabilities) names none, and an answer's launch is still its.
            self.session.answering(ident, deadline)
            row = self.answered_window(ident)
            opened = {**self.session.opened_took,
                      "asked_ms": round((time.monotonic() - began) * 1000)}
        else:
            opened = self.session.launch(ident, deadline)
            # The row the launch answered is the window: its place, and where it stands.
            row = opened
            if "shown_ms" in opened:
                # The app already shows its window: a person opening it again raises that window,
                # which is the one the step presses in afterwards. The ask is made as the app's
                # row offers it, so a window the strip has scrolled away from comes into view.
                self.asking()
                self.session.open(ident, deadline)
        # The window this op opened is the one the step after it presses in, whatever the walk
        # itself names: a walk of the whole desktop names no app, and its steps still look for
        # the places behind the sidebar of the app just opened.
        self.opened_window = row
        found = {"opened": ident, "waited_ms": round((time.monotonic() - began) * 1000)}
        # Where the open's time went: the ask (the action listed, then invoked) and the
        # window after it, as `Session.launch` timed them.
        for key in ("asked_ms", "listing_ms", "invoke_ms", "window_ms", "shown_ms"):
            if key in opened:
                found[key] = opened[key]
        return found

    def op_do(self, value) -> dict:
        """Run an action by its address and fail the step when it is refused:
        `[provider, resource, action, args?]`. For what the person does through
        the shell's own verbs, which every version of the shell publishes.

        `{"do": [...], "as": "provider"}` keeps what it answered under that name,
        as `act` does: a provider the person adds is named by the id the run
        gave it."""
        named = isinstance(value, dict)
        parts = value["do"] if named else value
        provider, resource, action = (pick(item, self.variant) for item in parts[:3])
        args = self.resolve(pick(parts[3], self.variant) if len(parts) > 3 else None)
        answer = self.session.invoke(provider, resource, action, args)
        if isinstance(answer, dict) and ("Failed" in answer or "Refused" in answer):
            raise Failed(f"{resource}#{action} answered {json.dumps(answer)[:500]}")
        if named and value.get("as"):
            self.served[value["as"]] = value_of(answer)
        return {"did": f"{resource}#{action}"}

    def op_act(self, value) -> dict:
        """Run the action `resource#action` the desktop lists now, with `args`,
        whichever provider lists it: `["shortcuts", "create", {...}]`, its
        answer kept as the step found it. For a workspace's own actions, whose
        provider id is the workspace's and not the same on the next run. A
        refusal fails the step, as a person's own press that does nothing is
        the finding.

        `{"do": [...], "as": "provider"}` keeps what it answered under that
        name, for a later step to name with `{"served": "provider.id"}`: a
        provider's id, and a stand-in's address, are the run's own, never the
        step file's."""
        named = isinstance(value, dict)
        parts = value["do"] if named else value
        as_name = value.get("as") if named else None
        resource, action = (pick(item, self.variant) for item in parts[:2])
        args = self.resolve(pick(parts[2], self.variant) if len(parts) > 2 else None)
        def find():
            # The rows that name the action, as a person's palette asks for it: the
            # device's whole catalogue is many pages, each read anew, and a press
            # never waits on all of them.
            rows = self.session.actions(action)
            return row_for(rows, resource, action) or row_for(
                rows, resource, action, kind=resource)

        row = until_value(f"the action {resource}#{action}", find, 30)
        answer = self.session.invoke_row(row, args)
        if isinstance(answer, dict) and ("Failed" in answer or "Refused" in answer):
            raise Failed(f"{resource}#{action} answered {json.dumps(answer)[:500]}")
        try:
            found = value_of(answer)
        except Failed:
            found = None
        if as_name and found is not None:
            self.served[as_name] = found
        return {"acted": f"{resource}#{action}", "provider": row.get("provider"),
                **({"value": found} if found is not None else {})}

    def resolve(self, value):
        """A value only the run knows: `{"served": "provider.id"}` is what the
        step that ran `as` `provider` answered, by the path under it, so a step
        can name an id or an address the desktop made up rather than one the
        file wrote."""
        return resolved(self.served, value)

    def op_serve(self, value) -> dict:
        """Start the stand-in service the capability under test speaks to, for a
        machine that has neither a projector nor a model provider of its own:
        `{"projector": true}` answers the display sheet on the wireless display
        broker's control socket, under the runtime directory the walk gives the
        session; `{"model-providers": true}` serves the loopback model providers
        and answers their addresses, for the walk to configure the person's
        provider with. It runs until this walk's session stops."""
        if value.get("projector"):
            socket = self.state / "projector" / "control.sock"
            self.service("projector-stand-in", ["--socket", str(socket)], wait=lambda: socket.exists())
            self.served["projector"] = str(socket)
            return {"projector": str(socket)}
        if value.get("model-providers"):
            out = self.service("fake-model-providers", ["--listen", "127.0.0.1:0"], lines=4)
            addresses = provider_addresses(out)
            self.served.update(addresses)
            return addresses
        if value.get("pages"):
            # A browser reaches this machine's loopback and refuses a file path:
            # the tree's test pages, served where a page can be opened.
            served = value["pages"]
            folder = REPO / (served.get("dir") or "crates/engines/chromium-host/test-pages")
            handler = functools.partial(PageServer, directory=str(folder))
            self.pages = ThreadingHTTPServer(("127.0.0.1", 0), handler)
            threading.Thread(target=self.pages.serve_forever, daemon=True).start()
            address = f"http://127.0.0.1:{self.pages.server_port}"
            if served.get("page"):
                address = f"{address}/{served['page']}"
            self.served["pages"] = address
            return {"pages": address, "dir": str(folder)}
        raise Failed(f"the step names a stand-in this walk does not know: {json.dumps(value)}")

    def service(self, binary: str, args: list[str], wait=None, lines: int = 0) -> str:
        """Start `binary` of the session build beside the session, with its own
        log, and answer what it said on its first `lines` lines once it is up."""
        path = BUILD / "bin" / binary
        if not path.is_file():
            raise Failed(f"the session build has no {binary} ({path})")
        self.out.mkdir(parents=True, exist_ok=True)
        log_path = self.out / f"{binary}-{self.variant}.log"
        log = log_path.open("wb")
        # The stand-in is the person's own program beside the session, as a
        # service of their login: it runs as the account, and the session
        # reaches its socket and its ports as the person.
        argv = [str(path), *args]
        if self.session.account is not None:
            argv = [*as_account(self.session.account), *argv]
        if not lines:
            proc = subprocess.Popen(argv, stdout=log, stderr=subprocess.STDOUT,
                                    start_new_session=True)
            self.services.append((proc, log))
            until_value(f"{binary} to be up (see {log_path})", wait or (lambda: True), 30)
            return ""
        proc = subprocess.Popen(argv, stdout=subprocess.PIPE, stderr=log,
                                start_new_session=True)
        self.services.append((proc, log))
        # Read the pipe itself, never a buffered reader around it: the reader would take
        # every line the program wrote into its own buffer, and a `select` on the pipe would
        # then wait for lines already in hand.
        fd = proc.stdout.fileno()
        os.set_blocking(fd, False)
        said: list[str] = []
        written = b""
        deadline = time.monotonic() + 20
        while len(said) < lines and time.monotonic() < deadline:
            try:
                chunk = os.read(fd, 65536)
            except BlockingIOError:
                chunk = b""
            if chunk:
                written += chunk
                said = [line for line in written.decode(errors="replace").splitlines() if line]
            elif proc.poll() is not None:
                break
            else:
                time.sleep(0.05)
        said = said[:lines]
        log.write((written.decode(errors="replace")).encode())
        if len(said) < lines:
            raise Failed(f"{binary} said {said} and no more (see {log_path})")
        proc.stdout.close()
        return "\n".join(said)

    def stop_services(self) -> None:
        """Stop the stand-ins this walk started: their sessions are the walk's."""
        if self.pages is not None:
            self.pages.shutdown()
            self.pages.server_close()
            self.pages = None
        for proc, log in self.services:
            try:
                os.killpg(proc.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                try:
                    os.killpg(proc.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
            log.close()
        self.services.clear()
    def published_row(self, value: dict) -> dict | None:
        """The first action the desktop lists that `value` names: its `action` (the operation),
        and where given the `kind` of resource it acts on, the start of that resource's address
        (`resource`), its application (`app`), words the catalogue finds it by (`about`) and the
        label its resource reads exactly (`label`, the row a person sees: `trip-plan.txt`). A row
        stands on an instance a person cannot name in advance (an entry, a transfer, a device),
        so it is found by what it is, never by its id."""
        for row in self.session.actions(value.get("about") or "", app=value.get("app")):
            at = address(row)
            if at is None or at[1] != value["action"]:
                continue
            action = row.get("action") or {}
            kind = action.get("resource_kind") or (row.get("resource") or {}).get("kind") or ""
            wanted = value.get("kind")
            # A tilolang app publishes its kinds as its package names them
            # (`tl.so.tilo.feeds.Library`), and a step names the type as a person reads it
            # ("Library"): the row is that kind when it is the named app's own type — the
            # step's app, or the one it names — and no other app's type of the same name.
            named = value.get("app") or self.v.get("id")
            own = f"tl.{named}.{wanted}" if wanted and named else None
            if wanted not in (None, kind) and kind != own:
                continue
            if value.get("app") not in (None, row.get("app_id")):
                continue
            if not at[0].startswith(value.get("resource") or ""):
                continue
            if value.get("label") not in (None, (row.get("resource") or {}).get("label")):
                continue
            return row
        return None

    def pick_arguments(self, row: dict, args) -> dict:
        """The reference each `{pick:param}` in `args` takes, by parameter: the candidates the
        parameter publishes (`pick: resource` with the kind it picks) as the catalogue lists
        them, and the first of them, as a person choosing the first of the devices a menu
        offers. The reference is `{app, kind, id, label}`, what an action's record parameter
        reads. A parameter whose kind offers nothing is the step's finding, said whole."""
        wanted = set(re.findall(r"\{pick:([^}]+)\}", json.dumps(args)))
        found: dict = {}
        for param in (row.get("action") or {}).get("params") or []:
            name = param.get("name")
            schema = param.get("schema") or {}
            if name not in wanted:
                continue
            if schema.get("pick") != "resource":
                raise Failed(
                    f"parameter {name!r} is no resource pick: {json.dumps(schema)[:300]}")
            kind = schema.get("resource_kind") or ""
            app = row.get("app_id") or ""
            # The resource is the row's own app's where the kind names it, which is how an app
            # publishes a resource of its types; another app's kind is listed by no app.
            rows = (self.session.actions("", app=app)
                    if kind.startswith(f"tl.{app}.") else self.session.actions(""))
            offered = [r for r in rows if (r.get("resource") or {}).get("kind") == kind]
            if not offered:
                raise Failed(
                    f"{row.get('resource', {}).get('label') or app} offers no {kind} to pick "
                    f"for {name!r}: the catalogue lists none")
            pick = offered[0].get("resource") or {}
            found[f"pick:{name}"] = {
                "app": offered[0].get("app_id") or "",
                "kind": kind,
                "id": pick.get("id") or "",
                "label": pick.get("label") or "",
            }
        return found

    def op_use(self, value) -> dict:
        """Run the action `value` names by what it is (`published_row`), once the desktop lists
        it, and fail the step when it is refused or never listed: `{"kind":
        "files.nearby-transfer", "action": "accept-nearby", "args": {...}}`. In the args,
        `{resource}` is the address of the resource the action stands on, `{id}` the part of
        it after its kind (`nearby-transfer:7f3a` gives `7f3a`), `{choice:param}` the first
        answer the action offers for its parameter `param` (a folder to save to), and `{name}` what an earlier
        op kept. `"keep": {"name": "path"}` keeps what the answer reads at each path
        (`at_path`), for a later op on any device; `"expect": {"path": value}` is what it must
        read there, and a path kept or expected that the answer lacks fails the step."""
        value = pick(value, self.variant)
        began, listed = time.monotonic(), dict(real_apps.LISTED)
        row = until_value(f"{value.get('kind') or ''}#{value['action']} to be published",
                          lambda: self.published_row(value), float(value.get("within", 30)))
        # What finding the row cost: how long, and the listings, pages and restarts it read.
        finding = {"found_ms": round((time.monotonic() - began) * 1000),
                   **{key: real_apps.LISTED[key] - listed[key] for key in listed}}
        resource = address(row)[0]
        offered = choices_of(row)
        args = pick(value.get("args"), self.variant) if "args" in value else None
        # What the action's picking parameters offer, read before the call so a step that picks
        # names the resources the row lists.
        picks = self.pick_arguments(row, args) if args is not None else {}
        for name in re.findall(r"\{choice:([^}]+)\}", json.dumps(args)):
            if f"choice:{name}" not in offered:
                takes = [(p.get("name"), p.get("choices"))
                         for p in (row.get("action") or {}).get("params") or []]
                raise Failed(
                    f"{resource}#{value['action']} offers no choice for {name!r}: it takes "
                    f"{takes}")
        kept = {**self.kept, "resource": resource, "id": resource.split(":", 1)[-1],
                **picks,
                **{f"choice:{name}": choice for name, choice in offered.items()}}
        args = filled(args, kept) if args is not None else None
        answer = self.session.invoke_row(row, args)
        if isinstance(answer, dict) and ("Failed" in answer or "Refused" in answer):
            raise Failed(f"{resource}#{value['action']} answered {json.dumps(answer)[:500]}")
        found = {"did": f"{resource}#{value['action']}", "finding": finding}
        try:
            found["value"] = value_of(answer)
        except Failed:
            pass
        for name, path in (value.get("keep") or {}).items():
            at = at_path(found.get("value"), path)
            if at is None:
                raise Failed(f"the answer of #{value['action']} has nothing at {path!r}: "
                             f"{json.dumps(found.get('value'))[:1500]}")
            self.kept[name] = at
        wrong = {path: at_path(found.get("value"), path)
                 for path, wanted in (value.get("expect") or {}).items()
                 if at_path(found.get("value"), path) != filled(wanted, self.kept)}
        if wrong:
            raise Failed(f"the answer of #{value['action']} reads {json.dumps(wrong)}, not "
                         f"{json.dumps({k: value['expect'][k] for k in wrong})}")
        return found

    def op_published(self, value) -> dict:
        """The desktop lists the action `value` names (`published_row`) within its patience
        (`"within"`, ten seconds): what a person can reach from the palette or a row's menu
        now, such as an incoming transfer's Save."""
        value = pick(value, self.variant)
        row = until_value(f"{value.get('kind') or ''}#{value['action']} to be published",
                          lambda: self.published_row(value), float(value.get("within", STEP_WITHIN)))
        return {"published": f"{address(row)[0]}#{value['action']}",
                "label": (row.get("action") or {}).get("action_label")}

    def op_has_file(self, value) -> dict:
        """The device holds a file named `name` whose bytes are `text`'s, anywhere in its own
        state: where a file sent to it or synced to it landed. The first such file is kept as
        evidence; one of that name with other bytes is the step's failure, named."""
        name, wanted = value["name"], value["text"].encode()
        root = self.session.state
        seen: list[str] = []

        def found() -> Path | None:
            seen.clear()
            for path in root.rglob(name):
                if not path.is_file() or "nearby-transfers" in path.parts:
                    continue
                try:
                    if path.read_bytes() == wanted:
                        return path
                except OSError:
                    continue
                seen.append(str(path.relative_to(root)))
            return None

        try:
            path = until_value(f"{name} with its bytes on this device", found,
                               float(value.get("within", 30)), 0.25)
        except Failed:
            raise Failed(f"no {name} with the bytes sent on this device"
                         + (f"; with other bytes at {seen}" if seen else "")) from None
        return {"has_file": str(path.relative_to(root))}

    def op_place_beside(self, value) -> dict:
        """Place the screen of the device this step runs on right of `device`'s screens, at the
        edge their placement gives them: what a person does in Settings, derived from the layout
        the session publishes, never a constant that a changed screen count would leave in empty
        canvas."""
        other = value.get("device")
        output = value.get("output")
        if not other or not output:
            raise Failed("place_beside names the device to stand beside and the screen to place")

        def shared() -> dict:
            return (self.session.state_dump() or {}).get("shared_input") or {}

        def arranged():
            shown = shared().get("displays") or []
            here = next((display for display in shown if display.get("local")), None)
            beside = place_beside(shown, other)
            return (beside, here) if here is not None and beside is not None else None

        (x, y), here = until_value(f"the layout to place this screen beside {other}",
                                   arranged, 20)
        row = until_value(
            "settings/display-person#place-display to be published",
            lambda: self.published_row({"resource": "settings/display-person",
                                        "action": "place-display"}),
            30,
        )
        self.session.invoke_row(row, {"device": here["device"], "output": output,
                                      "x": x, "y": y})
        return {"placed": here["device"], "output": output, "x": x, "y": y}

    def op_push_edge(self, value) -> dict:
        """Push the pointer past this device's screen edge toward the screen of another device
        of the person's that the shared layout puts beside it, as a person moving their mouse
        does: against the edge, a little past it, until the pointer goes on there
        (`shared_input.driving` names that device). `{"within": s}` is the patience. Which
        device and which edge are what this device's own state says, never assumed."""
        patience = float(value.get("within", 20)) if isinstance(value, dict) else 20.0

        def shared() -> dict:
            return (self.session.state_dump() or {}).get("shared_input") or {}

        def arranged():
            shown = [d for d in shared().get("displays") or [] if d.get("online")]
            here = next((d for d in shown if d.get("local")), None)
            there = next((d for d in shown if not d.get("local")), None)
            return (here, there) if here and there else None

        here, there = until_value("this device's layout to place another device's screen "
                                  "beside its own", arranged, patience)
        x, y, w, h = here["rect"]
        tx, ty, tw, th = there["rect"]
        lx, ly, lw, lh = here["local_rect"]
        middle = (lx + lw / 2, ly + lh / 2)

        def edge(by: float) -> tuple[float, float]:
            if tx >= x + w:
                return lx + lw - 1 + by, middle[1]
            if tx + tw <= x:
                return lx - by, middle[1]
            if ty >= y + h:
                return middle[0], ly + lh - 1 + by
            return middle[0], ly - by

        def move(by: float) -> None:
            px, py = edge(by)
            self.session.control({"op": "pointer_move", "x": px, "y": py})

        # The first push past the edge asks the other device for its input; once it lent it,
        # pushes past the edge without coming back go on there (resting on the edge again
        # starts the count over, as it keeps a pointer that only brushes the edge here).
        device = there.get("device")

        def lent():
            if device in (shared().get("leases") or []):
                return True
            move(0.0)
            move(10.0)
            return None

        def crossed():
            move(10.0)
            return shared().get("driving")

        try:
            until_value(f"{device} to lend this device its input", lent, patience, 0.5)
            driving = until_value(f"the pointer to go on to {device}'s screen",
                                  crossed, patience, 0.1)
        except Failed as error:
            said = {key: shared().get(key) for key in ("leases", "driving", "pointer",
                                                        "pointer_shown")}
            raise Failed(f"{error}; this device's shared input reads {json.dumps(said)}") \
                from None
        return {"driving": driving, "toward": there.get("device")}

    def op_windows(self, value) -> dict:
        """How many windows the desktop holds must be `value` (or at least
        `{"at_least": n}`), within ten seconds. The count the wait found is the one
        kept: reading every window once more would only repeat the look it ended on."""
        def count() -> int:
            return len(self.session.windows())

        # A count of none is a count: the wait takes a map, which is never falsy, so a desktop
        # that holds no window is answered rather than waited out.
        def at_least() -> dict | None:
            n = count()
            return {"windows": n} if n >= wanted else None

        def exactly() -> dict | None:
            n = count()
            return {"windows": n} if n == int(value) else None

        if isinstance(value, dict):
            wanted = int(value["at_least"])
            found = until_value(f"at least {wanted} windows", at_least, 10)
        else:
            found = until_value(f"{value} windows", exactly, 10)
        return found

    def op_focused(self, value) -> dict:
        """The window of `value` (an app's directory name or id) has the
        keyboard: what a person sees as the window in front."""
        ident = value if "." in value else real_apps.app_id(value)

        def front():
            return next((w for w in self.session.windows(ident)
                         if w.get("app_id") == ident and w.get("window") and w.get("active")),
                        None)
        until_value(f"the window of {ident} to have the keyboard", front, 10)
        return {"focused": ident}

    def search_hit(self, text: str) -> tuple[int, dict] | None:
        """The open search's row whose title holds `text`, once the search has
        stopped filling in, with its place in the list the person sees. The
        shell's own offers to search the web or ask the assistant name any words
        and find nothing, so they never count."""
        answer = self.session.search_rows()
        if answer.get("searching"):
            return None
        for index, row in enumerate(answer.get("rows") or []):
            title = row.get("title") or ""
            if text.lower() in title.lower() and not title.startswith(
                    ("Search the web for", "Send to Assistant")):
                return index, row
        return None

    def op_result(self, value) -> dict:
        """The open search lists a row of `value`'s words, within ten seconds."""
        text = pick(value, self.variant)
        index, row = until_shown(f"a search row of {text!r}", lambda: self.search_hit(text), 10, 0.02)
        return {"row": index, "title": row.get("title")}

    def op_choose_result(self, value) -> dict:
        """Choose the open search's row of `value`'s words, as Enter on it does."""
        text = pick(value, self.variant)
        index, row = until_shown(f"a search row of {text!r}", lambda: self.search_hit(text), 10, 0.02)
        self.session.invoke(SHELL, SHELL_RESOURCE, "choose-search-row", {"row": index})
        return {"chose": row.get("title"), "row": index}

    def op_open_every_tl_app(self, value) -> dict:
        """Open every tilolang app this session installed, one after another, as a person opens
        each from the launcher, and hold each to what a person sees: its window maps and draws
        its first frame, and the process showing it is still up once all are open. `value` may
        name the question an app asks before its window (`{"answers": {"mail": "Allow"}}`) and how
        long the apps are left open before they are read again (`"settle_s"`). A window process
        that ends before it shows anything (one that cannot read its link, or exits as it starts)
        is the step's finding, even where another took its place, as is a window whose instance
        its app's tilolang process was never handed (one that cannot start, or exits as it
        starts): such a window draws, and shows nothing of its app."""
        value = value if isinstance(value, dict) else {}
        answers, settle = value.get("answers", {}), float(value.get("settle_s", 3))
        installed = set(packages_of(self.spec, self.variant))
        apps = [(name, ident) for name, ident in tl_apps() if name in installed]
        if not apps:
            raise Failed("the session installed no tilolang app to open")
        opened, failed = {}, []
        for name, ident in apps:
            began = time.monotonic()
            try:
                if name in answers:
                    self.op_open({"app": ident, "answer": answers[name]})
                else:
                    self.session.launch(ident, 60)

                def drawn(ident=ident):
                    return next((w for w in self.session.windows(ident)
                                 if w.get("app_id") == ident and (w.get("frames") or 0) > 0), None)

                until_value(f"the first frame of {ident}", drawn, 30, 0.05)
                opened[ident] = round((time.monotonic() - began) * 1000)
            except Failed as error:
                failed.append(f"{ident}: {error}")
        time.sleep(settle)
        # A card where an app stopped working is listed as a row of its own, but it is no window
        # of the app: an app that left one is gone.
        shown = {w.get("app_id") for w in self.session.windows()
                 if w.get("kind") not in ("AppPlaceholder", "Stub")}
        gone = [ident for ident in opened if ident not in shown]
        ended = [line for line in self.session.log().splitlines()
                 if any(said in line for said in UNOPENED)]
        if failed or gone or ended:
            raise Failed("not every tilolang app opened and stayed up:"
                         + "".join(f"\n  did not open: {line}" for line in failed)
                         + "".join(f"\n  its window went: {ident}" for ident in gone)
                         + "".join(f"\n  {line.strip()[-300:]}" for line in ended[:10]))
        return {"opened": opened}

    def op_window_of(self, value) -> dict:
        """A window of the app `value` (directory name or id) is on the desktop."""
        ident = value if "." in value else real_apps.app_id(value)
        until_value(f"a window of {ident}",
                    lambda: any(w.get("app_id") == ident for w in self.session.windows(ident)), 15)
        return {"window_of": ident}

    def op_close_app(self, value) -> dict:
        """Close the window of the app `value`, by the tab it holds."""
        ident = value if "." in value else real_apps.app_id(value)
        window = next((w for w in self.session.windows(ident) if w.get("app_id") == ident), None)
        if window is None:
            raise Failed(f"no window of {ident} to close")
        self.session.invoke(SHELL, SHELL_RESOURCE, "close-tab", {"tab": str(window["tab"])})
        until_value(f"the window of {ident} to close",
                    lambda: all(w.get("app_id") != ident for w in self.session.windows(ident)), 10)
        return {"closed": ident}

    def op_hang_up(self, value) -> dict:
        """Switch off another device of the person, as closing that computer does: end
        `value`'s session and its daemon, so the workspace reaches it no more and a model it
        served reads offline on the devices that stay. A walk of one device has none to switch
        off, and the first device is the one that stays."""
        if self.devices is None:
            raise Failed(f"the walk has one device, so there is no {value!r} to hang up")
        self.devices.hang_up(value)
        return {"hung_up": value}

    def op_catalogue(self, value) -> dict:
        """Every capability the desktop publishes now, kept in the step: each
        action of the shell and of every app, by the app, the kind of resource it
        acts on and its operation (`so.tilo.file-explorer files.folder#add-bookmark`),
        with the words it reads in and the chord that reaches it. Instance ids are
        left out, so the same capability keys the same on every run and every
        device. `{"apps": [...]}` keeps only those applications'. The comparison
        holds this list to main's: one that went with no place named for it in
        app-walks/moved.json is a regression."""
        only = set(value.get("apps") or []) if isinstance(value, dict) else set()
        self.catalogued = {}
        for row in self.session.actions(""):
            action = row.get("action") or {}
            address_of = action.get("address") or {}
            app = row.get("app_id") or ""
            if not address_of.get("action") or (only and app not in only):
                continue
            kind = action.get("resource_kind") or (row.get("resource") or {}).get("kind") or ""
            key = f"{app} {kind}#{address_of['action']}"
            self.catalogued[key] = {
                "label": action.get("action_label"),
                **({"shortcut": action["shortcut"]} if action.get("shortcut") else {}),
                "params": sorted(p.get("name") for p in action.get("params") or []),
            }
        return {"capabilities": len(self.catalogued)}

    def op_state(self, value) -> dict:
        """What the desktop says it shows, as the session's own state reads it:
        `{"chrome.overlays.overview": true, "notifications#len": 1}` — each dotted
        path into `state_dump` (`#len` for how many a list holds) must read the
        value given within ten seconds (`"within"` sets another patience). Both
        shells publish the same state, so it names the overview being open, the
        session locked, a banner held, never a control of one shell."""
        value = pick(value, self.variant)
        if value is None:
            return {}
        wanted = {k: v for k, v in value.items() if k != "within"}
        deadline = patience(float(value.get("within", STEP_WITHIN)))

        def read(dump: dict, path: str):
            return at_path(dump, path)

        def differs() -> dict:
            dump = self.session.state_dump()
            return {k: read(dump, k) for k, v in wanted.items() if read(dump, k) != v}

        end = time.monotonic() + deadline
        left = differs()
        while left and time.monotonic() < end:
            time.sleep(0.05)
            left = differs()
        if left:
            raise Failed(f"the desktop's state reads {json.dumps(left)}, "
                         f"not {json.dumps({k: wanted[k] for k in left})}")
        return {"state": wanted}

    def op_restart(self, value) -> dict:
        """End the session and sign in again on the same state, or (`"app"`) quit
        only this walk's app and open it again: what a person meets after a
        reboot or a crash. What they chose and made must still be there, which
        the steps after it assert."""
        began = time.monotonic()
        if value == "app":
            self.quit_app()
            self.launch()
        else:
            self.session.restart()
            # The theme the restarted session comes back in is read again, not assumed.
            self.dark = None
        return {"restarted": value, "took_ms": round((time.monotonic() - began) * 1000)}

    def op_restart_app(self, value) -> dict:
        """Quit the app `value` (a directory name or its id, `true` for this
        walk's own app) and open it again through the desktop's launcher: the
        cold start a person meets when an app stops and they open it again,
        which must still show what they made. Closing its window ends it as a
        person's quit does; an app still running without one is forced to end,
        as a hung app is."""
        ident = self.v["id"] if value is True else (
            value if "." in value else real_apps.app_id(value))
        began = time.monotonic()
        window = next((w for w in self.session.windows(ident) if w.get("app_id") == ident), None)
        if window is not None:
            self.session.invoke(SHELL, SHELL_RESOURCE, "close-tab",
                                {"tab": str(window["tab"])})
            until_value(f"the window of {ident} to close",
                        lambda: all(w.get("app_id") != ident for w in self.session.windows(ident)), 30)
        # An app exits with its last window; one that stays is ended the way a
        # person ends an app that will not.
        try:
            until_value(f"{ident} to end", lambda: not self.session.processes(ident), 15)
            forced = False
        except Failed:
            forced = True
            if window is not None:
                self.session.invoke(SHELL, SHELL_RESOURCE, "force-quit-app",
                                    {"tab": str(window["tab"])})
                until_value(f"{ident} to end", lambda: not self.session.processes(ident), 30)
        if ident == self.v.get("id"):
            self.asking()
        self.session.launch(ident, 120)
        until_value(f"the window of {ident}",
                    lambda: next((w for w in self.session.windows(ident)
                                  if w.get("app_id") == ident), None), 60)
        return {"restarted": ident, "forced": forced,
                "took_ms": round((time.monotonic() - began) * 1000)}

    def op_window_frames(self, value) -> dict:
        """How many frames the window of `value` (a directory name or id, `true`
        for this walk's own app) has drawn, called twice in one step: the second
        call waits for the window to draw again after the ops between them, which
        is what a person sees when a choice reaches an open window without
        reopening it. A window that does not draw again is the step's finding."""
        ident = self.v["id"] if value is True else (
            value if "." in value else real_apps.app_id(value))

        def frames() -> int | None:
            window = next((w for w in self.session.windows(ident) if w.get("app_id") == ident),
                          None)
            return None if window is None else window.get("frames")

        drawn = frames()
        if drawn is None:
            raise Failed(f"no window of {ident} to count the frames of")
        before = self.frames_seen.get(ident)
        if before is None:
            self.frames_seen[ident] = drawn
            return {"frames": drawn}
        until_value(f"the window of {ident} to draw again",
                    lambda: (lambda n: n if n is not None and n > before else None)(frames()),
                    20, 0.05)
        self.frames_seen[ident] = frames()
        return {"frames": frames(), "drew_again": True}

    def op_scroll(self, value) -> dict:
        """Turn the wheel where the control `at` names, or over the middle of the app's content:
        `{"dy": -400}` turns the page down, as a wheel does, and `{"dy": 400, "at": "Appearance"}`
        turns it back up over that row. With `"to": "Add email"` it turns by `dy` a turn at a
        time until that control shows where a person can point at it, turning the other way at
        the list's end. "fully" waits for the whole height, including the input under a caption.
        Without `"to"` it turns once, and `"from_out_of_view"` names a control
        that must be listed showing nothing after the turn, read once that window has drawn it."""
        app = value.get("app", self.v.get("id"))

        def window():
            if "app" not in value:
                return self.window_of()
            # Files stays behind the document. Wait for Writer's frames.
            active = next((w for w in self.session.windows(app)
                           if w.get("app_id") == app and w.get("active")), None)
            if not active:
                raise Failed(f"{app} lost focus while scrolling")
            return active

        dy = float(value["dy"])
        at = value.get("at")
        to = value.get("to")

        def visible(target):
            return drawn(target) and (not value.get("fully")
                                      or target["shown"][3] >= target["rect"][3] - 0.5)

        # A control already where a person points at it is not scrolled to: the list it stands in
        # may show it at either end, and the row the wheel turns over may then be off screen.
        if to is not None and (found := control(self.session, to)) is not None and visible(found):
            return {"scrolled_to": to, "turns": 0, "at": at, "rect": found["shown"]}
        over = until_shown(f"the control {at!r}", lambda: control(self.session, at)) if at else None
        shown = over.get("shown") if over is not None and drawn(over) else None
        content = shown or window_area(window()) or (window() or {}).get("rect")
        if not content or len(content) != 4:
            raise Failed(f"no window of {app} to scroll in")
        x, y = content[0] + content[2] / 2, content[1] + content[3] / 2
        if to is None:
            self.session.control({"op": "scroll", "x": x, "y": y, "dy": dy})
            if out := value.get("from_out_of_view"):
                # A turn's frame reaches the listing after it is drawn: the control leaves the
                # screen a frame later, never in the look that turned the wheel.
                def gone() -> dict | None:
                    target = control(self.session, out)
                    return target if target is not None and not drawn(target) else None
                until_value(f"{out!r} to leave the screen", gone, TURN_END_WITHIN)
                return {"scrolled": dy, "at": at, "out_of_view": out}
            return {"scrolled": dy, "at": at}
        def settled() -> dict | None:
            # A turn eases the list to where it goes over several frames: the control is where a
            # person points at it once it stands still, not at the first frame it shows on.
            last = None
            for _ in range(60):
                found = control(self.session, to)
                if found is None:
                    return last
                if last is not None and found.get("shown") == last.get("shown"):
                    return found
                last = found
                before = self.session.presented_frames()
                try:
                    until(f"the frame after {to!r} moved",
                          lambda: self.session.presented_frames() > before,
                          TURN_FRAME_WITHIN, 0.01)
                except Failed:
                    # Nothing drew: the list stands still.
                    return found
            return last

        for turns in range(40):
            found = control(self.session, to)
            if found is not None and visible(found):
                stood = settled()
                if stood is not None and visible(stood):
                    return {"scrolled_to": to, "turns": turns, "at": at, "rect": stood["shown"]}
            frames = (window() or {}).get("frames", self.session.presented_frames())
            self.session.control({"op": "scroll", "x": x, "y": y, "dy": dy})
            with contextlib.suppress(Failed):
                # A turn with nowhere left to go draws nothing; a frame late on a busy machine
                # still moves the list, so the end is read once this window's turn is drawn.
                until(f"the window of {app} to draw the turn",
                      lambda: (window() or {})
                      .get("frames", self.session.presented_frames()) > frames,
                      TURN_END_WITHIN, 0.01)
            if (window() or {}).get("frames", self.session.presented_frames()) == frames:
                dy = -dy
        raise Failed(f"no turn of the wheel by {dy} brings {to!r} into view")

    def op_scroll_to(self, value) -> dict:
        """Wheel a sheet's list until the row `to` stands in the middle of the sheet, as a person
        scrolls to it: `{"to": "Notes", "in": "Set up a backup", "above": "Cancel"}` names the
        sheet (the surface its heading names, around the list) and the answer under its list. A
        row the list holds past its edge, or has not drawn yet, is wheeled to where it is wholly
        seen: between a third of the way down the sheet, past its heading, and the answer. A
        row the list never brings there is the step's failure."""
        wanted = pick(value["to"], self.variant)
        sheet_name, lower_name = value["in"], value["above"]

        def sheet():
            # Read the row and both edges from one frame. A sheet can still be
            # opening, or grow when the device publishes its installed apps.
            targets = targets_of(self.session, [sheet_name, lower_name, wanted])
            lower = named_in(targets, lower_name)
            if lower is None or not drawn(lower):
                return None
            # Ignore a control behind the sheet that has the same title.
            for target in targets:
                if matches(target, sheet_name) and drawn(target):
                    cx, cy, cw, ch = target["rect"]
                    if cy < lower["rect"][1] < cy + ch:
                        bottom = lower["rect"][1] - 8
                        top = cy + (bottom - cy) / 3
                        return cx + cw / 2, top, bottom, named_in(targets, wanted)
            return None

        for turns in range(80):
            # The first frame after a wheel turn can show the row on its
            # way past. Read through the easing before deciding to stop
            # or sending another turn in the same direction.
            previous = None

            def settled():
                nonlocal previous
                current = sheet()
                if current is not None and current == previous:
                    return current
                previous = current
                return None

            x, top, bottom, found = until_value(
                f"the sheet {sheet_name!r} around {lower_name!r} to settle", settled,
                TURN_END_WITHIN if turns else 30.0, 0.08)
            y = (top + bottom) / 2
            # Pixel input ends with a finger lift and can coast past a
            # whole sheet. Use wheel notches for a bounded turn. Even
            # a clipped row has a position that tells us which way.
            turn = 4
            if found is not None and found.get("rect") and found["rect"][3] > 0:
                _, fy, _, fh = found["rect"]
                if drawn(found) and fy >= top and fy + fh <= bottom:
                    return {"scrolled_to": wanted, "turns": turns, "rect": found["rect"]}
                offset = fy + fh / 2 - y
                up = offset < 0
                if abs(offset) < bottom - top:
                    turn = 2
            else:
                # A virtual list may not have placed the row yet.
                up = turns >= 30
            before = self.session.presented_frames()
            self.session.control({"op": "scroll", "x": x, "y": y,
                                  "unit": "notch", "dy": turn if up else -turn})
            # The turn's own frame, before another is decided on: the controls are read as drawn,
            # and a read taken before that frame says the row did not move, so the turn after it
            # scrolls past the row the first one brought into view.
            try:
                until(f"the frame the turn of {sheet_name!r} drew",
                      lambda: self.session.presented_frames() > before,
                      TURN_FRAME_WITHIN, 0.01)
            except Failed:
                # A turn with nowhere left to go draws nothing, and the read says so.
                pass
        last = named_in(targets_of(self.session, [wanted]), wanted)
        raise Failed(f"the sheet {sheet_name!r} never shows {wanted!r} above {lower_name!r}: "
                     f"it stands at {last['rect'] if last else None}, the list from {top} to {bottom}")

    def op_local_mail_server(self, value) -> dict:
        """Start the tree's stand-in mail server and stage it as the provider of
        the address a mail account is added against (`lab@story.tilo.test`, its
        `imap.` and `smtp.` servers on this machine): one made-up login and three
        made-up messages, a certificate this machine trusts. `value` may name
        the password (`{"password": ...}`); it is stopped when the walk ends. A
        session already running reads the trust bundles it started with, so a
        step that adds an account after this one restarts the session."""
        if self.mail is None:
            self.mail = LocalMailServer(self.out / "mail-stand-in")
        return self.mail.stage()

    def op_local_icloud_server(self, value) -> dict:
        """`local_mail_server` for an iCloud account: the double serves `lab@icloud.com`'s
        mail and its calendar "Personal" under one app password (`{"password": ...}`), at
        iCloud's own server names on this machine. One provider is staged per walk."""
        if self.mail is not None:
            raise Failed("a walk stages one mail provider")
        password = value.get("password", MAIL_PASSWORD) if isinstance(value, dict) else MAIL_PASSWORD
        self.mail = ICloudDouble(self.out / "icloud-double", password)
        return self.mail.stage()

    def op_local_speed_server(self, value) -> dict:
        """The server a speed test measures against: Cloudflare's endpoints at
        `speed.cloudflare.com` on this machine, under the name the app declares, so the test
        measures and completes. Staged as the mail provider is, with the machine's files put
        back when the walk ends. `{}`, or `{"restart": ...}` which nothing reads: a step after
        it restarts the session as `restart` does."""
        return self.local_https("speed-double", [SPEED_NAME])

    def op_local_weather_server(self, value) -> dict:
        """Serve the synthetic forecast and air quality once, then refuse further requests."""
        names = ["api.open-meteo.com", "air-quality-api.open-meteo.com", "geocoding-api.open-meteo.com"]
        return self.local_https("weather-double", names, value)

    def local_https(self, directory, names, replies=None) -> dict:
        if self.https is not None:
            raise Failed("a walk stages one HTTPS server")
        self.https = LocalHttpsServer(self.out / directory, names, replies)
        return self.https.stage()

    def handler_read(self, value, prior):
        """Read the very document the file opened. The package alias offers
        root actions too, but has no document read of its own."""
        root = value.get("handler_root")
        record = value.get("record")
        app = (record or value)["app"]
        operation = "read" if record else value["operation"]
        operations = [record["with_action"], operation] if record else [operation]
        if (app != self.opening_file or not self.file_handler or not self.files_instance
                or not isinstance(root, str) or not re.fullmatch(r"tl:" + re.escape(app) + r":root-\w+", root)):
            raise Failed("expected the opened file handler and its document")
        workspace = self.files_instance[2]

        def place():
            window = self.file_destination(app)
            if (not window or self.file_handler != (app, window["window"], window["tab"], workspace)
                    or "resource" not in window or "item" not in window):
                raise Failed("the file handler or its document changed")
            # A layout can name an item under the root (a sheet or photo).
            # Keep its whole address pinned, even though read targets its parent.
            resource = window["resource"]
            if resource is not None and (not isinstance(resource, str)
                    or not re.fullmatch(re.escape(root) + r"(?:/[^/]+)*", resource)):
                raise Failed("the file handler is showing another document")
            item = window["item"]
            if item is not None and (not isinstance(item, str) or not item):
                raise Failed("invalid file handler item")
            return resource, item

        shown = place()
        peer, rows = self.live_root(app, root, workspace, operations)
        if prior is not None and prior != (peer, shown):
            raise Failed("the file handler or provider changed between reads")
        if place() != shown:
            raise Failed("the file handler changed during lookup")
        request = real_apps.invocation(peer, *address(rows[operation]), value.get("args"), 10000)
        output = checked_output(self.session, request, operation)
        if "value" not in output or (record and at_path(output["value"], "item") != root):
            raise Failed("the file handler did not return the requested document")
        if self.live_root(app, root, workspace, operations)[0] != peer or place() != shown:
            raise Failed("the file handler or provider changed during the read")
        return (peer, shown), f"{app} {operation}", output["value"]

    def op_read(self, value, *, record_row=None) -> dict:
        """Call a read action and hold what it answered to the choices a person
        made: `{"app": "so.tilo.settings", "operation": "inspect-appearance",
        "args": {...}, "is": {"theme": "dark"}}` finds the action the app
        publishes, whatever resource it is on — a bound resource's id changes
        every run — and requires each dotted path into the answer's value to
        read the value given (`#len` for how many it lists). `contains` holds
        the whole answer's words to a text instead, for a read of a document.
        `fresh` holds each named path's ISO time to having been written within
        that many seconds, so a value left from before this run proves nothing.
        `"do": [provider, resource, action, args?]` calls an exact address.
        `"record": {"app": ..}` reads the app's own root record: the read
        `app` publishes on the root resource its window shows, which is its own
        and not another app's record it also draws. For an app with several
        records, `with_action` names an action on the one to read.
        `handler_root` binds a file handler's read to its open window and live provider.
        `{"within": seconds}` asks again while the app catches up with typing
        that commits a moment later. A read that is refused, or answers
        something else, is the step's finding."""
        within = float(value.get("within", 0)) if isinstance(value, dict) else 0.0
        end = time.monotonic() + within
        handler = None

        def call() -> tuple[str, object]:
            nonlocal handler
            if "handler_root" in value or (self.opening_file and record_row is None):
                handler, invoked, result = self.handler_read(value, handler)
                return invoked, result
            if "record" in value:
                app = value["record"]["app"]
                # The app's own root resource, minted afresh each run: the record its
                # window shows, never one of another app it draws beside its own.
                row = record_row
                if row is not None:
                    own = address(row)[0]
                elif (app == "so.tilo.store"
                      and value["record"].get("with_action") == "import_package"):
                    workspace = held_workspace(self.session)
                    self.store_window(workspace)
                    peer, rows = self.live_root(app, STORE_ROOT, workspace, ["import_package", "read"])
                    if peer != self.install_provider:
                        raise Failed("the Store provider changed after installation")
                    own, row = STORE_ROOT, rows["read"]
                elif marker := value["record"].get("with_action"):
                    sibling = app_action(self.session, app, marker)
                    if sibling is None:
                        raise NotListed(f"{app} publishes no {marker!r}")
                    own = address(sibling)[0]
                else:
                    own = own_resource(self.session, app)
                row = row or app_action(self.session, app, "read", own)
                if row is None:
                    # A read the step was told to make and the app publishes none of, once its
                    # `within` is spent, is the step's finding, said whole: the family's walks
                    # go on after it.
                    raise NotListed(
                        f"{self.v.get('id') or self.variant}, step {self.step_index} "
                        f"({self.step_id}): no read row: {app} publishes no 'read' of its "
                        f"root {own}")
                if value.get("private"):
                    # Private records may contain file references, even on failure.
                    request = real_apps.invocation(row["provider"], *address(row), value.get("args"), 10000)
                    try:
                        result = checked_output(self.session, request, "private read")["value"]
                        if at_path(result, "item") != own:
                            raise Failed("read of another document")
                    except (KeyError, Failed):
                        raise Failed(f"{app}'s read returned no unambiguous result") from None
                    if record_row is None and app == "so.tilo.store":
                        self.store_window(held_workspace(self.session))
                    return f"{app}'s own read", result
                reply = (self.session.invoke_row(row, value["args"]) if "args" in value
                         else self.session.invoke_row(row))
                return f"{app}'s own read", value_of(reply)
            if "app" in value:
                app, operation = value["app"], value["operation"]
                args = value.get("args")

                if app == FILES_APP and operation in ("selected_entries", "clipboard_status"):
                    if args is not None:
                        raise Failed(f"{operation} takes no arguments")
                    output = self.files_call(operation)
                    if "value" not in output:
                        raise Failed(f"{operation} returned no value")
                    return f"{app} {operation}", output["value"]

                def row_now():
                    row = app_action(self.session, app, operation)
                    if row is None and args:
                        # Several rows of one operation (a pane's `open-pane`): the one
                        # whose parameters take the arguments named.
                        names = set(args)
                        row = next((a for a in self.session.actions(operation, app=app)
                                    if a.get("app_id") == app and address(a)
                                    and address(a)[1] == operation
                                    and names <= {p.get("name") for p in
                                                  (a.get("action") or {}).get("params") or []}), None)
                    return row

                # The rows an app publishes are read while it republishes them: an app that
                # just acted lists them a moment later, as a person's own press waits for it.
                try:
                    row = until_value(f"{app}'s {operation!r}", row_now, patience(STEP_WITHIN))
                except Failed:
                    row = None
                if row is None:
                    raise NotListed(f"{app} publishes no {operation!r}")
                return f"{app} {operation}", value_of(self.session.invoke_row(row, args))
            call_parts = value["do"]
            provider, resource, action = (pick(item, self.variant) for item in call_parts[:3])
            args = pick(call_parts[3], self.variant) if len(call_parts) > 3 else None
            return (f"{resource}#{action}",
                    value_of(self.session.invoke(provider, resource, action, args)))

        def trouble(invoked: str, answer) -> str | None:
            if "contains" in value:
                text = pick(value["contains"], self.variant)
                if text not in json.dumps(answer, ensure_ascii=False):
                    return (f"{invoked} answered no {text!r}: "
                            f"{json.dumps(answer, ensure_ascii=False)[:2000]}")
            wanted = {path: pick(each, self.variant)
                      for path, each in (value.get("is") or {}).items()}
            actual = {path: at_path(answer, path) if path else answer for path in wanted}
            wrong = {path: actual[path] for path, each in wanted.items() if actual[path] != each}
            if wrong:
                if value.get("private"):
                    return f"{invoked} did not match {', '.join(wrong)}"
                return (f"{invoked} answered {json.dumps(wrong)} for "
                        f"{json.dumps({k: wanted[k] for k in wrong})}")
            # A time an app or its program wrote: each named path must have been written within
            # the seconds it allows, so a value left from before this run is no proof of now.
            fresh = {path: float(each) for path, each in (value.get("fresh") or {}).items()}
            stale = {}
            for path, limit in fresh.items():
                # An empty path is the answer itself: a read that answers a time and nothing else.
                at = answer if path in ("", ".") else at_path(answer, path)
                age = seconds_since(at)
                if age is None or age > limit:
                    stale[path] = at
            if stale:
                return (f"{invoked} last wrote {json.dumps(stale)}, not within "
                        f"{json.dumps(fresh)} seconds")
            return None

        while True:
            try:
                invoked, answer = call()
            except NotListed as not_listed:
                if time.monotonic() >= end:
                    raise Failed(str(not_listed)) from None
                time.sleep(0.2)
                continue
            if value.get("decode_json"):
                try:
                    answer = json.loads(answer)
                except (TypeError, ValueError):
                    raise Failed(f"{invoked} did not return JSON text") from None
            if value.get("app") == FILES_APP and value.get("operation") in (
                    "clipboard_status", "selected_entries"):
                paths = answer
                if value["operation"] == "clipboard_status":
                    if (not isinstance(answer, dict) or set(answer) != {"paths", "cut"}
                            or type(answer["cut"]) is not bool):
                        raise Failed("invalid Files clipboard")
                    paths = answer["paths"]
                if not isinstance(paths, list) or any(not isinstance(path, str) for path in paths):
                    raise Failed("invalid Files paths")
            problem = trouble(invoked, answer)
            if problem is None or time.monotonic() >= end:
                break
            time.sleep(0.2)
        if problem is not None:
            raise Failed(problem)
        if value.get("private"):
            return {"read": invoked, "matched": True}
        return {"read": invoked, "is": {path: pick(each, self.variant)
                                        for path, each in (value.get("is") or {}).items()},
                "answered": json.dumps(answer, ensure_ascii=False)[:4000],
                **({"contains": value["contains"]} if "contains" in value else {}),
                **({"fresh": value["fresh"]} if "fresh" in value else {})}

    def op_do_app(self, value) -> dict:
        """Run an action the app publishes, found by the app and the operation
        rather than by a resource id that changes every run:
        `{"app": "so.tilo.settings", "operation": "open-pane", "args": {"pane":
        "power"}}`. The listing is read after a step that moved the window may still
        hold the actions of the page before: the rows are waited for as a press waits
        for the control it names. A refusal fails the step."""
        app, operation = value["app"], value["operation"]
        args = value.get("args")
        names = set(args or ())
        if app == FILES_APP and operation == "key_on":
            if (names != {"focused", "key"} or any(not isinstance(v, str) or not v for v in args.values())
                    or not value.get("require_completed")):
                raise Failed("expected one typed Files row command")
            self.op_files_here(value["folder"])
            self.files_call(operation, args)
            return {"did": f"{app} {operation}", "args": args, "resource": FILES_ROOT,
                    "instance": self.files_instance, "completed": True}

        def rows():
            found = [a for a in self.session.actions(operation, app=app)
                     if a.get("app_id") == app and address(a) and address(a)[1] == operation]
            if names:
                found = [a for a in found if names <= {p.get("name") for p in
                                                       (a.get("action") or {}).get("params") or []}]
            return found

        listed = until_value(
            f"{app} to publish {operation!r} taking {sorted(names)}",
            rows, self.PRESS_ANY_WITHIN, 0.05)
        if value.get("require_completed") and len(listed) != 1:
            raise Failed(f"ambiguous {app} {operation}")
        answer = self.session.invoke_row(listed[0], args)
        if value.get("require_completed") and (
                not isinstance(answer, dict) or set(answer) != {"Completed"}
                or not isinstance(answer["Completed"], dict)
                or not isinstance(answer["Completed"].get("output"), dict)):
            raise Failed(f"{app} {operation} did not complete")
        if isinstance(answer, dict) and ("Failed" in answer or "Refused" in answer):
            raise Failed(f"{app} {operation} answered {json.dumps(answer)[:500]}")
        return {"did": f"{app} {operation}", "args": args, "answered": json.dumps(answer)[:2000]}

    def op_press_when_any(self, value) -> dict:
        """Press the first of `selectors` drawn within `within` seconds (ten by
        default), and say which; none coming is not a failure: a question an app
        asks only the first time it opens, which it then goes on without."""
        offered = [s for s in map(lambda o: alternative(o, self.variant), value["selectors"]) if s]
        deadline = float(value.get("within", STEP_WITHIN))

        def shown():
            for selector in offered:
                target = control(self.session, selector)
                if target is not None and drawn(target):
                    return target
            return None

        end = time.monotonic() + patience(deadline)
        target = shown()
        while target is None and time.monotonic() < end:
            time.sleep(0.1)
            target = shown()
        if target is None:
            return {"pressed": None, "offered": offered}
        x, y, w, h = target["rect"]
        self.session.click_at(x + w / 2, y + h / 2)
        return {"pressed": target.get("name"), **self.identity(target)}

    def file_destination(self, ident):
        windows = self.session.windows()
        owners = [w for w in windows if w.get("app_id") == FILES_APP and w.get("window")]
        others = [w for w in windows if w.get("window") and w.get("app_id") != FILES_APP]
        if not self.files_instance or len(owners) != 1:
            raise Failed("the Files window changed during the open")
        owner, = owners
        if (owner["window"], owner.get("tab")) != self.files_instance[:2]:
            raise Failed("the Files tab changed during the open")
        if not others:
            return None
        if len(others) != 1 or others[0].get("app_id") != ident:
            raise Failed(f"the file opened in an unexpected window instead of {ident}")
        handler, = others
        if not handler.get("active"):
            return None
        if (owner.get("active") is not False
                or window_workspace(self.session, owner, handler) != self.files_instance[2]):
            raise Failed("the file handler changed workspace or focus")
        return handler

    def op_wait_window(self, value) -> dict:
        """Wait for the window of the app `value` (a directory name or id) to be
        the shell's, within `within` seconds (a minute by default)."""
        ident = value if isinstance(value, str) else value["app"]
        ident = ident if "." in ident else real_apps.app_id(ident)
        deadline = float(value.get("within", 60)) if isinstance(value, dict) else 60.0
        if self.opening_file:
            if self.opening_file != ident:
                raise Failed("the requested window differs from the file handler")

            window = until_value(f"the active window of {ident}",
                                 lambda: self.file_destination(ident), deadline)
            self.file_handler = (ident, window["window"], window["tab"], self.files_instance[2])
            return {"window": ident, "instance": window["window"], "tab": window["tab"],
                    "workspace": self.files_instance[2]}
        until_value(f"the window of {ident}",
                    lambda: next((w for w in self.session.windows(ident)
                                  if w.get("app_id") == ident), None), deadline)
        return {"window": ident}

    def op_theme(self, value) -> dict:
        if self.v.get("id") is None:
            self.switch_shell_theme(bool(value))
        else:
            return {"theme": "dark" if value else "light", **self.switch_app_theme(bool(value))}
        return {"theme": "dark" if value else "light"}

    def op_close(self, _value) -> dict:
        self.close_window()
        return {"closed": True}

    def files(self) -> Path:
        """Where a person's files are: the folder of the workspace the session runs in the
        mount the machine serves (`TILO_WORKSPACE_ROOTS/.workspaces/<id>`, as a device's
        login gives it), or the session's own home where the walk runs on a machine that
        serves none (a developer's own desktop). The mount's root is no one's: a file
        written there lies outside every workspace. A step's fixture is written in the
        one tree the apps read, never in a second beside it."""
        if self.machine is not None and self.machine.account is not None:
            return self.workspace_folder()
        return self.session.state / "home"

    def workspace_folder(self) -> Path:
        """The folder of the workspace the session runs in the machine's mount, once the
        files daemon serving that workspace has made it: the workspace in front is waited
        for until it is one this computer holds, as the shell shows one of its own until
        its daemon names the person's."""
        account = self.session.account
        if account is None or (account.pw_uid, account.pw_gid) != (
                self.machine.account.pw_uid, self.machine.account.pw_gid):
            raise Failed("the session account does not own the machine's workspace")
        workspace = until_value(
            "the workspace the session runs", lambda: held_workspace(self.session), 60)
        folder = self.machine.WORKSPACE / ".workspaces" / workspace
        until(f"the workspace's folder {folder} in the mount",
              lambda: self.machine.directory_ready(folder), 120.0, 0.2)
        return folder

    def place(self, source: Path, name: str) -> Path:
        """`source`'s bytes at `name` where the person's files are, written as the session
        account's own when a machine serves them (the workspace's mount admits the write
        as the person's), and recorded as the path a step names."""
        destination = self.files() / name
        account = self.session.account
        if account is None:
            destination.parent.mkdir(parents=True, exist_ok=True)
            if source != destination:
                shutil.copyfile(source, destination)
            return self.session.own(destination)
        if source == destination:
            raise Failed("a fixture must be prepared outside the workspace mount")
        run([*as_account(account), "install", "-d", "-m", "0755", "--",
             str(destination.parent)])
        run([*as_account(account), "install", "-m", "0644", "--", str(source),
             str(destination)])
        return destination

    def placed_size(self, path: Path) -> int:
        """Measure the placed file, including on a mount that refuses the harness."""
        account = self.session.account
        if account is None:
            return path.stat().st_size
        return int(run([*as_account(account), "stat", "-c", "%s", "--", str(path)]))

    def fixture(self, name: str) -> Path:
        """The scratch file a fixture is made in before [`place`](Self::place) writes it
        where a person's files are: the walk's own state, which the account may write."""
        path = self.state / "fixtures" / name
        path.parent.mkdir(parents=True, exist_ok=True)
        return path

    def op_file(self, value) -> dict:
        """Write the step's fixture file where a person's file chooser reaches
        it, and record its path: a Markdown file the app imports."""
        name, text = value["name"], value["text"]
        made = self.fixture(name)
        made.write_text(text)
        path = self.place(made, name)
        return {"file": str(path)}

    def op_image(self, value) -> dict:
        """Write a picture where a person's file chooser reaches it, and record
        its path: `{"name": "beach.png"}` writes a 64-by-64 PNG in two colours
        of the name's own, which an app that shows photographs can import. Two
        names are two pictures, so a step that imports a few imports a few."""

        name = pick(value["name"], self.variant) if isinstance(value["name"], dict) \
            else value["name"]
        made = self.fixture(name)
        made.write_bytes(picture_named(name))
        path = self.place(made, name)
        return {"image": str(path)}

    def op_image_copy(self, value) -> dict:
        """Read the mount as the session account. A stale destination, a
        move, or two files with the same wrong bytes must all fail."""
        import hashlib
        name, folder = value["name"], value["folder"]
        root = self.files()
        account = self.session.account
        prefix = as_account(account) if account is not None else []
        if value.get("before"):
            if run([*prefix, "ls", "-A", "--", str(root / folder)]):
                raise Failed("the destination was not empty before Paste")
        paths = [root / name]
        if not value.get("before"):
            paths.append(root / folder / name)
        expected = hashlib.sha256(picture_named(name)).hexdigest()
        sums = run([*prefix, "sha256sum", "--", *map(str, paths)]).splitlines()
        if [line[:64] for line in sums] != [expected] * len(paths):
            raise Failed("the original or pasted picture differs from the fixture")
        return {"matched": [str(path.relative_to(root)) for path in paths]}

    def op_fixture(self, value) -> dict:
        """Put a step's fixture file where a person's file chooser reaches it,
        as a file of the tree rather than text written by the step: a video has
        bytes a step file cannot say. The step names the file under the walk's
        `fixtures/` and the name it is reached by."""
        name, source = value["name"], value["from"]
        made = self.fixture(name)
        shutil.copyfile(WALKS / "fixtures" / source, made)
        path = self.place(made, name)
        return {"file": str(path), "bytes": self.placed_size(path)}

    def op_clip(self, value) -> dict:
        """Make a short VP9/AAC video where a person's file chooser reaches it, so a walk
        needs no committed media. The clip is generated once per walk (GStreamer, else
        ffmpeg), a few hundred kilobytes, and contains no third-party media. `subtitles`
        adds one subtitle track carrying that line, so a walk can choose it and turn it off;
        `chapters` names chapters a second apart, so a walk can jump to one."""
        name = value["name"]
        made_path = self.fixture(name)
        subtitles = value.get("subtitles")
        chapters = value.get("chapters") or []
        cues = None
        metadata = None
        if subtitles:
            cues = self.fixture(f"{name}.srt")
            cues.write_text(
                "1\n00:00:00,000 --> 00:00:01,500\n%s\n" % subtitles)
        if chapters:
            metadata = self.fixture(f"{name}.ffmeta")
            lines = [";FFMETADATA1"]
            for at, chapter in enumerate(chapters):
                lines += [
                    "[CHAPTER]",
                    "TIMEBASE=1/1000",
                    "START=%d" % (at * 1000),
                    "END=%d" % ((at + 1) * 1000),
                    "title=%s" % chapter,
                ]
            metadata.write_text("\n".join(lines) + "\n")
        # A second name alone is still the same content-addressed clip.
        seconds = int(value.get("seconds", 2))
        alternate = value.get("alternate", False)
        pattern = "smpte" if alternate else "ball"
        source = "testsrc2" if alternate else "testsrc"
        gst = [
            "gst-launch-1.0", "-e", "-q",
            "mp4mux", "name=mux", "!", "filesink", f"location={made_path}",
            "videotestsrc", f"num-buffers={25 * seconds}", f"pattern={pattern}", "!",
            "video/x-raw,width=160,height=120,framerate=25/1", "!",
            "videoconvert", "!", "vp9enc", "!", "queue", "!", "mux.video_0",
            "audiotestsrc", f"num-buffers={(48000 * seconds + 1023) // 1024}", "samplesperbuffer=1024", "wave=silence", "!",
            "audio/x-raw,rate=48000,channels=1", "!", "audioconvert", "!",
            "avenc_aac", "!", "aacparse", "!", "queue", "!", "mux.audio_0",
        ]
        ffmpeg = [
            "ffmpeg", "-y", "-loglevel", "error",
            "-f", "lavfi", "-i", f"{source}=size=160x120:rate=25:duration={seconds}",
            "-f", "lavfi", "-i", "anullsrc=channel_layout=mono:sample_rate=48000",
        ]
        if metadata is not None:
            # Video and silence are inputs 0 and 1. Keep chapters at input 2
            # even when the same clip also carries a subtitle stream.
            ffmpeg += ["-i", str(metadata)]
        if cues is not None:
            ffmpeg += ["-i", str(cues), "-c:s", "srt"]
        if metadata is not None:
            ffmpeg += ["-map_metadata", "2", "-map_chapters", "2"]
        ffmpeg += [
            "-shortest", "-c:v", "libvpx-vp9", "-b:v", "64k", "-c:a", "aac", str(made_path),
        ]
        made = None
        # A clip with subtitles is muxed by ffmpeg alone: the text stream is the point.
        for program in ((ffmpeg,) if cues is not None or metadata is not None else (gst, ffmpeg)):
            if shutil.which(program[0]) is None:
                continue
            try:
                run(program)
            except Failed:
                continue
            if made_path.is_file() and made_path.stat().st_size > 0:
                made = program[0]
                break
        if made is None:
            raise Failed("no gst-launch-1.0 or ffmpeg to make the walk's clip")
        path = self.place(made_path, name)
        return {"file": str(path), "bytes": self.placed_size(path), "made_by": made}

    def op_cards(self, value) -> dict:
        """Write a vCard file of `count` contacts where a person's file chooser reaches it:
        an import's progress is only worth seeing when there is work, so a walk says how many."""
        name = value["name"]
        count = int(value.get("count", 1000))
        made = self.fixture(name)
        cards = []
        for n in range(1, count + 1):
            cards.append(
                "BEGIN:VCARD\r\nVERSION:4.0\r\nFN:Person %d\r\n"
                "EMAIL;TYPE=work:person%d@example.org\r\nEND:VCARD\r\n" % (n, n)
            )
        made.write_text("".join(cards))
        path = self.place(made, name)
        return {"file": str(path), "cards": count, "bytes": self.placed_size(path)}

    def op_tone(self, value) -> dict:
        """Write a song's fixture where a person's file chooser reaches it: a few seconds
        of a tone, made here rather than carried in the tree, which keeps no binary of its own.
        The step names the file, how long it runs and its pitch."""
        import math
        import struct
        import wave

        name = value["name"]
        seconds = float(value.get("seconds", 4))
        hertz = float(value.get("hz", 440))
        made = self.fixture(name)
        rate = 8000
        frames = bytearray()
        for index in range(int(rate * seconds)):
            at = index / rate
            sample = 0.7 * math.sin(2 * math.pi * hertz * at)
            frames += struct.pack("<h", int(sample * 9000))
        with wave.open(str(made), "wb") as song:
            song.setnchannels(1)
            song.setsampwidth(2)
            song.setframerate(rate)
            song.writeframes(bytes(frames))
        path = self.place(made, name)
        return {"file": str(path), "bytes": self.placed_size(path)}

    def op_pdf(self, value) -> dict:
        """Write a PDF drawing `text` on each of its `pages` (one unless said) in
        Helvetica where a person's files are, so a walk opens a document a reader
        can actually read and page through."""
        name, text = value["name"], value.get("text", "A page")
        pages = int(value.get("pages", 1))
        made = self.fixture(name)
        made.write_bytes(pdf_with_pages(text, pages))
        path = self.place(made, name)
        return {"file": str(path), "bytes": self.placed_size(path), "pages": pages}

    def op_epub(self, value) -> dict:
        """Write a one-chapter EPUB where a person's files are: its title, author
        and chapter, as a book a reader opens."""
        import zipfile

        name = value["name"]
        title = value.get("title", "A book")
        author = value.get("author", "Ada Ferrer")
        chapters = value.get("chapters") or [
            {"title": value.get("chapter_title", title),
             "body": value.get("chapter", "The first chapter.")}
        ]
        made = self.fixture(name)
        container = (
            '<?xml version="1.0"?>\n'
            '<container version="1.0" '
            'xmlns="urn:oasis:names:tc:opendocument:xmlns:container">\n'
            '  <rootfiles><rootfile full-path="OEBPS/content.opf" '
            'media-type="application/oebps-package+xml"/></rootfiles>\n'
            "</container>"
        )
        manifest = "".join(
            f'    <item id="c{index}" href="c{index}.xhtml" '
            'media-type="application/xhtml+xml"/>\n'
            for index in range(1, len(chapters) + 1)
        )
        spine = "".join(f'<itemref idref="c{index}"/>'
                        for index in range(1, len(chapters) + 1))
        package = (
            '<?xml version="1.0"?>\n'
            '<package xmlns="http://www.idpf.org/2007/opf" version="3.0">\n'
            '  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">\n'
            f"    <dc:title>{title}</dc:title>\n"
            f"    <dc:creator>{author}</dc:creator>\n"
            "    <dc:language>en</dc:language>\n"
            "  </metadata>\n"
            "  <manifest>\n"
            f"{manifest}"
            "  </manifest>\n"
            f"  <spine>{spine}</spine>\n"
            "</package>"
        )
        with zipfile.ZipFile(made, "w") as book:
            book.writestr("mimetype", "application/epub+zip")
            book.writestr("META-INF/container.xml", container)
            book.writestr("OEBPS/content.opf", package)
            for index, chapter in enumerate(chapters, 1):
                page = (
                    '<?xml version="1.0"?>\n'
                    '<html xmlns="http://www.w3.org/1999/xhtml"><body>'
                    f"<h1>{chapter['title']}</h1><p>{chapter['body']}</p></body></html>"
                )
                book.writestr(f"OEBPS/c{index}.xhtml", page)
        path = self.place(made, name)
        return {"file": str(path), "bytes": self.placed_size(path),
                "chapters": len(chapters)}

    def op_package(self, value) -> dict:
        """Sign the package `name` ([`package_dir`]) as a `.tapp` where a person's files are:
        a package the Store reviews when it is opened."""

        name = value["name"] if isinstance(value, dict) else value
        shown = value.get("as") if isinstance(value, dict) else None
        out = self.out / "build" / self.variant / "package"
        if isinstance(value, dict) and value.get("unverified"):
            # The session trusts its own publisher and every prebuilt app's.
            # tilolang creates a fresh private identity at a new path. Keep it
            # outside the report and discard it before placing the signed file.
            workspace = held_workspace(self.session)
            if not workspace or not shown or shown in self.packages:
                raise Failed("expected one new package in the active workspace")
            with tempfile.TemporaryDirectory() as scratch:
                identity = Path(scratch).resolve() / "publisher.json"
                built = build_tapp(name, out, self.state, identity=identity)
                publisher = run([str(BUILD / "bin/tilo-runtime-bundle"), "key", "pubkey",
                                 "--identity", str(identity)]).strip()
            size = built.stat().st_size
            root = inspected_package(built, publisher, size)
            self.place(built, shown)
            self.packages[shown] = (workspace, root, publisher, size)
            return {"file": shown, "bytes": size}
        built = build_tapp(name, out, self.state)
        path = self.place(built, shown or f"{name}.tapp")
        return {"file": str(path), "bytes": self.placed_size(path)}

    def op_succeeded(self, value) -> dict:
        """Unlike requires (step selection), gate an operation on an earlier result."""
        prior = [step for step in self.steps if step["id"] == value]
        if len(prior) != 1 or "failed" in prior[0]:
            raise Failed(f"expected one successful {value} step in this walk")
        return {"succeeded": value}

    def review_button(self, value):
        """Bind the Store record and its visible warning to the file we made."""
        name, app = value["file"], value["app"]
        if name not in self.packages:
            raise Failed("no signed fixture for this review")
        workspace, root, publisher, size = self.packages[name]
        if (held_workspace(self.session) != workspace
                or inspected_package(self.files() / name, publisher, size, self.session.account) != root):
            raise Failed("the package or its workspace changed")
        key = " ".join(publisher[i:i+4] for i in range(0, 16, 4))
        # A press of install_reviewed(s) names the published action on the
        # very Store root that imported the file. Use one catalogue snapshot.
        store = "so.tilo.store"
        self.store_window(workspace)
        peer, rows = self.live_root(store, STORE_ROOT, workspace,
                                    ["import_package", "install_reviewed", "read"])
        # A collection's default page can omit this app. Read by identity
        # and require exactly one match, including the full public key.
        self.op_read({"record": {"app": store},
                      "args": {"field": "apps", "where": {"identity": app}},
                      "is": {"fields.reviewed_app": app, "fields.reviewed_root": root,
                             "fields.reviewed_file.file.name": name,
                             "fields.reviewed_file.file.size": size,
                             "fields.apps.count": 1, "fields.apps.items#len": 1,
                             "fields.apps.items.0.fields.identity": app,
                             "fields.apps.items.0.fields.publisher": publisher,
                             "fields.apps.items.0.fields.key": key,
                             "fields.apps.items.0.fields.trust": "unverified",
                             "fields.apps.items.0.fields.installed": ""},
                      "private": True}, record_row=rows["read"])
        review = {"reviewed_app": app, "reviewed_root": root, "publisher": publisher,
                  "key": key, "provider": peer, "install": STORE_ROOT + ID_SEP + "install_reviewed"}
        target = self.install_target(value, review)
        review["window"], review["tab"] = target[:2]
        return review, target

    def store_window(self, workspace):
        window, area = self.focused_window("so.tilo.store")
        surface = window.get("surface") or {}
        if (window_workspace(self.session, window) != workspace or not self.files_instance
                or self.files_instance[2] != workspace
                or self.file_handler != (window["app_id"], window["window"], window["tab"], workspace)
                or "resource" not in window or window["resource"] not in (None, STORE_ROOT)
                or surface.get("mapped") is not True or surface.get("covered_by")
                or surface.get("clip") is not None):
            raise Failed("the Store review has no matching workspace or window")
        return window, area

    def install_target(self, value, review):
        workspace = self.packages[value["file"]][0]
        window, area = self.store_window(workspace)
        warning = f"Signed with key {review['key']}. Install it only if you know who made it."
        button = "Install reviewed package"
        names = [value["title"], "Unverified publisher", warning, button]
        forbidden = ["Package installed. Open it from its app details.",
                     "App Store wants to use the internet", "Package verified"]
        # The warning and action must both come from the client that will take the press.
        offered, guard = client_targets(self.session, dict(window, workspace_id=workspace))
        shown = self.targets_inside(area, offered)
        labels = [t["name"] for t in shown]
        if (any(label not in labels for label in names)
                or [label for label in labels if label.startswith("Signed with key ")] != [warning]
                or any(label in labels for label in forbidden)):
            raise Failed("the Store is not showing the fixture publisher's warning")
        buttons = [t for t in offered if t.get("name") == button
                   or t.get("identity") == review["install"]]
        if (len(buttons) != 1 or buttons[0] not in shown or buttons[0]["name"] != button
                or buttons[0].get("identity") != review["install"]
                or buttons[0].get("pressable") is not True or not buttons[0].get("shown")):
            raise Failed("expected one visible, enabled Store install action")
        x, y, w, h = part_to_press(button, buttons[0])
        guard["target"] = clear_client_point(window, offered, (x + w / 2, y + h / 2), buttons[0])
        return (window["window"], window.get("tab"), tuple(window.get("rect") or ()), area,
                tuple(buttons[0].get("rect") or ()), guard, (x, y, w, h))

    def op_review_package(self, value) -> dict:
        review, _ = self.review_button(value)
        return review

    def successful_op(self, step_id, name) -> dict:
        self.op_succeeded(step_id)
        step = next(step for step in self.steps if step["id"] == step_id)
        matches = [op for op in step["ops"] if name in op and op.get("found")]
        if len(matches) != 1:
            raise Failed(f"expected one successful {name} in {step_id}")
        return matches[0]

    def op_press_reviewed(self, value) -> dict:
        """Only press after a complete, successful review, including its shots."""
        prior = self.successful_op(value, "review_package")
        package = prior["review_package"]
        name = package["file"]
        if name in self.installs_sent:
            raise Failed("Install was already pressed for this package")
        review, target = self.review_button(package)
        if review != prior["found"]:
            raise Failed("the package changed since its review")
        # click_named acts as a caller. Install needs the person's press.
        current = self.install_target(package, review)
        if current != target:
            raise Failed("the Store window or Install button moved before the press")
        x, y, w, h = current[-1]
        self.installs_sent.add(name)
        try:
            reply = click_client(self.session, current[-2], (x + w / 2, y + h / 2))
        except (TypeError, ValueError) as error:
            raise Failed("invalid Install reply") from error
        if reply != {"ok": {}}:
            raise Failed("Install press was not acknowledged")
        self.install_provider = review["provider"]
        return {"pressed": "Install reviewed package", "key": review["key"], "file": name}

    def op_installed_package(self, value) -> dict:
        installed = self.successful_op(value, "press_reviewed")["found"]
        package = self.packages.get(installed.get("file"))
        if not package or held_workspace(self.session) != package[0]:
            raise Failed("the installed package belongs to another workspace")
        return installed

    def answer_selector(self, value):
        """Answer one new call by exact action. The requester defaults to the walk's
        app. A program permission also names the words the person is asked."""
        if (not isinstance(value, dict)
                or value.keys() - {"app", "action", "words", "resolution"}):
            raise Failed("answer expects an app, action, optional words and resolution")
        resolution = value.get("resolution", "approve")
        action, words = value.get("action"), value.get("words")
        app = value.get("app", self.v.get("id"))
        if (not isinstance(app, str) or not app or not isinstance(action, str)
                or resolution not in ("approve", "decline")
                or (words is not None and not isinstance(words, str))
                or (action == "session.asks#answer" and not words)
                or (action != "session.asks#answer"
                    and not re.fullmatch(re.escape(app) + r"#[^#\s]+", action))):
            raise Failed("answer needs a specific question and a one-time resolution")
        return app, action, words, resolution

    def op_answer(self, value) -> dict:
        """A single explicit answer, or one of a step's declared independent answers."""
        app, action, words, resolution = self.answer_selector(value)
        workspace = held_workspace(self.session)
        if not workspace or self.answer_workspace not in (None, workspace):
            raise Failed("no matching workspace in front to answer the question")
        self.answer_workspace = workspace
        if self.opening_file and (self.opening_file != app or self.files_instance[2] != workspace):
            raise Failed("question outside the requested file handler or workspace")
        since_ms = int((self.file_press if self.opening_file else self.step_epoch) * 1000)
        person = session_person(self.session)
        seen = []

        def one_raised_here(pinned=None):
            nonlocal seen
            seen = self.waiting_asks(workspace)
            current = asks_since_start(seen, since_ms)
            if self.pending_answers is None:
                question = answerable_ask(current)
                if question:
                    check_question(question, workspace, app, action, words, resolution, person, since_ms)
                    if question["id"] in self.resolves_sent:
                        raise Failed(f"question {question['id']} was already answered")
                return question

            # Validate the entire set before answering any of it. An already observed
            # second question cannot disappear or be replaced while the first is taken.
            if len(current) != len(seen):
                raise Failed("unexpected earlier question or file picker")
            found = {}
            for row in current:
                key = row["asked"].get("action")
                if not isinstance(key, str) or key not in self.pending_answers or key in found:
                    raise Failed("unexpected or duplicate question")
                expected = self.answer_selector(self.pending_answers[key])
                if expected[0] != app:
                    raise Failed("unexpected second requester")
                check_question(row, workspace, *expected, person, since_ms)
                if row["id"] in self.resolves_sent:
                    raise Failed(f"question {row['id']} was already answered")
                if self.pinned_questions.setdefault(key, row) != row:
                    raise Failed("a pending question changed")
                found[key] = row
            if self.pinned_questions.keys() - found.keys():
                raise Failed("a pending question disappeared")
            if pinned is not None:
                return found.get(pinned)
            return next((found[k] for k in self.pending_answers if k in found), None)

        try:
            question = until_value(f"the question from {app} for {action}", one_raised_here, 30)
        except Failed as error:
            raise Failed(f"{error}; calls waiting: {question_names(seen)}; "
                         f"{getattr(self, 'asks_read', 'nothing was read')}") from error
        if self.pending_answers is not None:
            action = question["asked"]["action"]
            app, action, words, resolution = self.answer_selector(self.pending_answers[action])
        invocation = question["id"]
        shot = f"{self.step_index:02d}-{self.step_id}-asked"
        if self.answered:
            shot += f"-{len(self.answered) + 1}"
        asked_shot = self.shots / f"{shot}.png"
        self.session.snapshot(asked_shot)
        self.shots_held.append({"shot": shot, "path": str(asked_shot)})
        again = one_raised_here(action)
        if (not again or again["id"] != invocation or again["asked"] != question["asked"]
                or again["started_ms"] != question["started_ms"]
                or held_workspace(self.session) != workspace or session_person(self.session) != person):
            raise Failed(f"question {invocation} changed before it could be answered")
        # The control socket accepts <workspace>/<record>. The receipt belongs to
        # this resolve call, whose id is distinct from the question's record id.
        request = real_apps.invocation(INVOCATIONS_APP, f"{workspace}/{invocation}",
                                       ASKED_RESOLVE, {"resolution": resolution}, 10000)
        # A lost reply does not make it safe to answer this id again, even
        # in a later step. Only a successful resolve counts as answered.
        self.resolves_sent.add(invocation)
        # resolve_kept_here returns ActionOutput::default(), serialized as {}.
        if checked_output(self.session, request, f"resolve of {invocation}") != {}:
            raise Failed(f"resolve of {invocation} did not complete with empty output")
        self.answered[invocation] = resolution
        if self.pending_answers is not None:
            del self.pending_answers[action]
            del self.pinned_questions[action]

        def taken():
            # A session question can disappear altogether. An app's call may
            # still be running, and may already have raised the next question.
            return not any(row.get("id") == invocation and row["status"] == "waiting"
                           for row in self.invocations(workspace))

        until(f"the answer to {invocation} to be taken", taken, 30)
        asked = question["asked"]
        return {"answered": words or asked["action"], "resolution": resolution,
                "question": invocation, "shot": shot}

    def before_choice(self, selector, target):
        """Bind the next choice to the app the walk named, just before its press."""
        app = self.chooser_app
        window, area = self.focused_window(app)
        workspace = window_workspace(self.session, window)
        if (self.answer_workspace not in (None, workspace)
                or "/" in workspace or ID_SEP in workspace):
            raise Failed("invalid workspace before the chooser press")
        person = session_person(self.session)
        rows = self.invocations(workspace, launch=True)
        if any(row.get("asked") or row["status"] == "waiting" for row in rows):
            raise Failed("a question already waits before the chooser press")
        device = chooser_device(self.session, person)
        # Keep the menu selector's widest-row rule, but never break ties by list order.
        menu = isinstance(selector, dict) and "menuitem" in selector
        name = selector["menuitem"] if menu else selector
        candidates = [t for t in targets_of(self.session, [selector])
                      if matches(t, name) and drawn(t) and t.get("pressable") is True]
        if menu:
            candidates = [t for t in candidates if t["rect"][2] >= target["rect"][2]]
            # The toolbar and its open menu can report the same row. A pointer
            # press has one destination only when every reported field agrees.
            if candidates and all(t == target for t in candidates):
                candidates = [target]
        if (window.get("active") is not True or candidates != [target]
                or self.targets_inside(area, candidates) != [target]):
            raise Failed("expected one chooser control inside the active app")
        self.chooser_start = (app, workspace, person, device, {r.get("id") for r in rows},
                              int(time.time() * 1000))

    def choice_path(self, value, mode):
        """Resolve a single fixture in this workspace, as the mount's owner."""
        folder = self.files()
        if (not isinstance(value, dict) or set(value) - {"name", "path", "mode"}
                or ("name" in value) == ("path" in value) or mode not in ("open", "save")):
            raise Failed("choose needs one file and an open or save mode")
        name = value.get("name", value.get("path"))
        if not isinstance(name, str) or not name or "\0" in name:
            raise Failed("invalid chooser file")
        path = Path(name) if "path" in value else folder / name
        if (path.parent != folder or path.name in ("", ".", "..")
                or "name" in value and path.name != name):
            raise Failed("expected a file in the walk's workspace")
        if self.session.account is not None:
            # GNU realpath allows a missing final component for exports.
            owner = as_account(self.session.account)
            resolved = Path(run([*owner, "realpath", "--", str(path)]).removesuffix("\n"))
        else:
            resolved = path.resolve()
        if resolved != path:
            raise Failed("the chooser path was redirected")
        if mode == "open":
            if self.session.account is not None:
                run([*owner, "test", "-f", str(path)])
            elif not path.is_file():
                raise Failed("the chosen file is missing")
        if mode == "save" and self.export_size(path) is not None:
            raise Failed("the export destination already exists")
        return path

    def export_size(self, path):
        """Only a new, regular, nonempty file proves the export took effect."""
        if self.session.account is None:
            try:
                info = path.lstat()
            except FileNotFoundError:
                return None
            if not stat.S_ISREG(info.st_mode):
                raise Failed("expected a regular export")
            return info.st_size
        # A successful search with no match distinguishes absence from a denied read.
        pattern = re.sub(r"([*?\[\\])", r"\\\1", path.name)
        found = run([*as_account(self.session.account), "find", str(path.parent),
                     "-maxdepth", "1", "-mindepth", "1", "-name", pattern, "-printf", "%y %s"])
        if not found:
            return None
        if not re.fullmatch(r"f [0-9]+", found):
            raise Failed("expected a regular export")
        return int(found[2:])

    def op_choose(self, value) -> dict:
        """Answer exactly one fresh program file question and follow the original call."""
        start, self.chooser_start = self.chooser_start, None
        if not start:
            raise Failed("no chooser press to answer")
        app, workspace, person, device, previous, since = start
        mode = value.get("mode", "open") if isinstance(value, dict) else None
        deadline = time.monotonic() + 60

        def current():
            rows = self.invocations(workspace, launch=True)
            if (held_workspace(self.session) != workspace or session_person(self.session) != person
                    or chooser_device(self.session, person) != device):
                raise Failed("the workspace or person changed during the file choice")
            if time.monotonic() >= deadline:
                raise Failed("late chooser response")
            return rows

        def question():
            waiting = [r for r in current() if r.get("asked") or r["status"] == "waiting"]
            if not waiting:
                return None
            if len(waiting) != 1:
                raise Failed("ambiguous file question")
            row, = waiting
            if (row["status"] != "waiting" or not row.get("asked")
                    or not re.fullmatch(r"[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}", row["id"])
                    or row.get("failure") is not None or row.get("ended_ms") is not None
                    or row["id"] in previous or row["id"] in self.resolves_sent
                    or type(row.get("started_ms")) is not int or row["started_ms"] <= since):
                raise Failed("unexpected or stale file question")
            check_question(row, workspace, app, "session.asks#answer", None, "approve",
                           person, since, chooser=True)
            return row

        pinned = until_value("the file chooser to ask for a file", question, 60)
        path = self.choice_path(value, mode)
        if question() != pinned:
            raise Failed("the file question changed before the answer")
        check_file_scope(pinned["asked"], device, path, mode)
        if (held_workspace(self.session) != workspace or session_person(self.session) != person
                or chooser_device(self.session, person) != device or time.monotonic() >= deadline):
            raise Failed("the file question changed before the answer")
        ident = pinned["id"]
        request = real_apps.invocation(INVOCATIONS_APP, f"{workspace}/{ident}", ASKED_RESOLVE,
                                       {"resolution": "approve", "files": [path.as_uri()]}, 10000)
        self.answer_workspace = workspace
        self.resolves_sent.add(ident)
        sent = time.monotonic()
        if checked_output(self.session, request, f"resolve of {ident}") != {}:
            raise Failed("unexpected file resolve output")
        if time.monotonic() - sent >= 10:
            raise Failed("late file resolve receipt")
        deadline = sent + 60
        self.answered[ident] = "approve"

        waiting = "the chooser has not delivered the answer"

        def taken():
            nonlocal waiting
            # Resolve admits the call again. Only ProgramAsks.answer can complete
            # that call. A synthetic question may leave no listing row behind.
            done = choice_delivered(self.session, workspace, ident)
            for row in current():
                if row == pinned and not done:
                    continue
                if row.get("asked") or row["status"] == "waiting":
                    raise Failed("unexpected question after the file answer")
                if row.get("id") == ident:
                    by = row.get("by") or {}
                    if (row["status"] not in ("running", "ended") or row.get("failure") is not None
                            or row.get("action") != pinned["action"]
                            or row.get("person") not in (None, person)
                            or not isinstance(by, dict) or by.get("kind") != "person"
                            or by.get("id") != person):
                        raise Failed("the recorded file call changed")
                    if row["status"] != "ended":
                        done = False
            if not done:
                return False
            if mode == "open":
                return True
            size = self.export_size(path)
            waiting = "the export was not created" if size is None else "the export is empty"
            return size

        try:
            until(f"the file chooser to take {path.name!r}", taken, 60)
        except Failed as error:
            if str(error).startswith(TIMED_OUT):
                raise Failed(f"{error}: {waiting}") from error
            raise
        if (time.monotonic() >= deadline or held_workspace(self.session) != workspace
                or session_person(self.session) != person or chooser_device(self.session, person) != device):
            raise Failed("late or misplaced file choice")
        return {"chose": str(path), "question": ident}

    # -- a step ---------------------------------------------------------------------------

    def open_tabs(self) -> set | None:
        """The tabs of the windows the shell holds now: what a step found open before it began.
        None where the walk reads no session, or where it does not answer yet: a step that
        starts the session finds nothing open."""
        if self.session is None:
            return None
        try:
            return {w["tab"] for w in self.session.windows() if w.get("tab") is not None}
        except Failed:
            return None

    def close_opened(self, found_open: set | None) -> list:
        """Close each window the shell holds that was not open in `found_open`, except the
        window of the app this walk is of, which every later step reads: what a failed step
        left open. Answers the apps whose windows it closed."""
        if found_open is None:
            return []
        opened = [w for w in self.session.windows()
                  if w.get("tab") is not None and w["tab"] not in found_open
                  and w.get("app_id") != self.v.get("id")]
        for window in opened:
            self.session.invoke(SHELL, SHELL_RESOURCE, "close-tab", {"tab": str(window["tab"])})
        tabs = {window["tab"] for window in opened}
        if tabs:
            until_value("the windows the failed step opened to close",
                        lambda: all(w.get("tab") not in tabs for w in self.session.windows()),
                        10)
        return [window.get("app_id") for window in opened]

    def step(self, index: int, step: dict) -> dict:
        global patience_cut_by
        began = time.monotonic()
        # When this step began, on the clock the calls' own records keep: an `answer` takes the
        # call this step's press raised, never one that waited before it.
        self.step_epoch = time.time()
        self.opening_file = None
        self.pending_answers = None
        self.answered.clear()
        self.answer_workspace = None
        self.step_index, self.step_id = index, step["id"]
        theme_waited_before = self.theme_waited_ms
        record = {"id": step["id"], "said": step["said"], "ops": [], "found": [],
                  **({"timed": True} if step.get("timed") else {})}
        dark = step.get("dark", False)
        ops = step.get("ops") or []
        if isinstance(ops, dict):
            # The same errand, reached differently: a menu here, a context menu
            # there. The step says what the person is doing; the version says how.
            ops = ops[self.variant]
        self.catalogued = None
        self.listed = None
        self.frames_seen = {}
        self.shots_held = []
        record["shots_held"] = self.shots_held
        self.opened_window = None
        self.sidebar_failure = None
        self.step_on = step.get("on")
        cut_by = patience_cut_by
        # A step that looks for what a failed step should have typed cannot find it: it fails at
        # once, saying which step it hangs on, instead of waiting out its patience.
        hung = hangs_on(looked_for(ops), self.unmade)
        if hung is not None:
            word, by = hung
            record["failed"] = (f"not reached: it looks for {word!r}, which step {by!r} should "
                                f"have made, and {by!r} failed")
            record["not_reached_for"] = by
            record["took_ms"] = 0
            for typed in typed_by(ops, self.variant):
                self.unmade.setdefault(typed, step["id"])
            self.steps.append(record)
            print(f"  {record['id']}: failed — {record['failed']} (0 ms)", file=sys.stderr)
            return record
        found_open = self.open_tabs()
        # What the app's own processes do from here to its waits being met: the programs the
        # session's store holds, and the tilolang hosts that run their instances. Read before the
        # walk looks at the surface or shoots anything, so the walk's own work is never the
        # app's. A walk whose session names no process tree keeps the wall clock alone.
        roots = app_roots(self.session, getattr(self, "daemon", None))
        store = getattr(self.session, "store", None)
        work_began = app_work(roots, store) if roots else None
        try:
            if step.get("answers_in_any_order"):
                self.pending_answers = {}
                self.pinned_questions = {}
                for spec in (op["answer"] for op in ops if "answer" in op):
                    _, action, _, _ = self.answer_selector(spec)
                    if action in self.pending_answers:
                        raise Failed("duplicate answer selector")
                    self.pending_answers[action] = spec
            self.chooser_start = None
            for position, op in enumerate(ops):
                # Only the press immediately before a declared choice can start it.
                self.chooser_app = None
                if position + 1 < len(ops) and "choose" in ops[position + 1]:
                    if not ("press" in op or "press_any" in op):
                        raise Failed("choose requires a press")
                    self.chooser_app = next((r["found"]["opened"] for r in reversed(record["ops"])
                                             if "open" in r), self.v.get("id"))
                    if not self.chooser_app:
                        raise Failed("no requester named for this file choice")
                # Each op's own time, so a step over its budget says where the time went, and
                # both instants it spans by the session log's clock — the one it began and the
                # one it answered — so what the session and its processes logged of it is read
                # from the same moment, and a wait is never mistaken for a gap after the op
                # before it.
                op_began = time.monotonic()
                op_epoch = time.time()
                if self.pending_answers and "answer" in op:
                    selectors = self.pending_answers.copy()
                    found = self.op(op)
                    answered, = selectors.keys() - self.pending_answers.keys()
                    op = {"answer": selectors[answered]}
                else:
                    found = self.op(op)
                record["ops"].append({**op, "found": found,
                                      "epoch": round(op_epoch, 3),
                                      "done": round(time.time(), 3),
                                      "took_ms": round((time.monotonic() - op_began) * 1000)})
            # Multiple explicit answers may follow one press. The step still has
            # to leave no unanswered yes-only call after its final answer.
            if self.answer_workspace is not None:
                if held_workspace(self.session) != self.answer_workspace:
                    raise Failed("the workspace changed after answering")
                chosen = any("choose" in op for op in ops)
                pending = [row for row in self.waiting_asks(self.answer_workspace)
                           if chosen or row["asked"].get("files") is None]
                if pending:
                    raise Failed(f"questions still waiting after the step: {question_names(pending)}")
            # What a person waited: the press the step opens with to the instant its own waits
            # were met — the app's content on screen — read here, before the walk looks at the
            # surface, checks a window is not blank, or shoots anything of its own. A step that
            # opened an app also says the first frame the session presented (`open_ms`), which
            # can be an empty window: information beside the wait, never the wait.
            pressed = next((op["epoch"] for op in record["ops"]
                            if "launch" in op and "epoch" in op), None)
            first = next((op["epoch"] for op in record["ops"] if "epoch" in op), None)
            if pressed is None:
                pressed = first
            if pressed is not None:
                record["content_ms"] = max(0, round((time.time() - pressed) * 1000))
            if work_began is not None:
                # The work beside the wait: what the step's processes ran, and what they waited
                # for a core. A step whose wall clock grew because the node was busy keeps its
                # work, and that is what `compare` holds it to.
                ran, waited = app_work(roots, store)
                record["work_ms"] = max(0, round((ran - work_began[0]) / 1_000_000))
                record["waited_ms"] = max(0, round((waited - work_began[1]) / 1_000_000))
            if any("window_of" in op for op in record["ops"]):
                self.hold_open(record, step.get("open_budget_ms"))
            # Whatever this step waited for, the window it leaves open says the app: a window
            # that drew nothing of the app is a blank window, and no wait on a word catches one
            # whose words the shell draws itself. The step looks at the surface once: the blank
            # check and the controls it records read that same look, and an op that listed
            # every control as the step's last has already taken it.
            targets = self.listed if self.listed is not None else self.session.targets()
            self.require_shown(targets)
            if self.catalogued is not None:
                record["catalogue"] = self.catalogued
            shots_began = time.monotonic()
            # Each part of the shots on its own: the shot, the switch to the dark theme, the dark
            # shot and the switch back, so a step whose shots cost more says which part did.
            shots_spent: dict[str, int] = {}

            def spent(part: str, began_at: float) -> None:
                shots_spent[part] = round((time.monotonic() - began_at) * 1000)

            if step.get("shot", True):
                name = f"{index:02d}-{step['id']}"
                part_began = time.monotonic()
                record["shot"] = self.shot(name)
                spent("shot", part_began)
                if self.devices is not None:
                    # Each further device is shot too: what reached it is the step's point.
                    record["device_shots"] = {
                        device: self.on_device(device, lambda device=device: self.shot(
                            f"{name}-{device}"))
                        for device in self.devices.further()}
                if dark:
                    part_began = time.monotonic()
                    record["shot_dark"] = self.theme_shot(name, True, spent)
                    spent("dark", part_began)
                    part_began = time.monotonic()
                    if self.v.get("id") is None:
                        self.switch_shell_theme(False)
                    else:
                        # The next step shoots the light theme: the switch stands on the
                        # display before the walk goes on, as a dark shot's does.
                        self.switch_app_theme(False)
                    spent("back_to_light", part_began)
            record["shots_ms"] = round((time.monotonic() - shots_began) * 1000)
            # A window the accessibility tree reads whole can still show something else: the
            # display shows the shell's background where its surface should be, or a frame the
            # app drew in the appearance before. Every shot of the step looks at the pixels
            # where the window stands.
            for held in self.shots_held:
                shown = held.get("pixels")
                if shown is None:
                    continue
                surface = (held.get("window") or {}).get("surface")
                if shown["drawn_percent"] < WINDOW_DRAWN_PERCENT:
                    raise Failed(
                        f"shot {held['shot']}: the window of {self.v.get('id')} shows one flat "
                        f"colour ({shown['drawn_percent']:.2f}% drawn on it): its surface is not "
                        f"on the display; the compositor holds {json.dumps(surface)}")
                # Checked by the theme the app says it draws with; a window whose app says none
                # (one the shell draws) by the shell's.
                said = held.get("app_draws_dark")
                said = held.get("shell_draws_dark") if said is None else said
                if said is not None and not theme_shown(shown, said):
                    raise Failed(
                        f"shot {held['shot']}: the window of {self.v.get('id')} draws "
                        f"{'dark' if said else 'light'} (its app says "
                        f"{held.get('app_draws_dark')}, the shell {held.get('shell_draws_dark')}), "
                        f"and the display shows it on #{shown['ground']} and its chrome on "
                        f"#{shown['chrome']}: a frame from the appearance before; the "
                        f"compositor holds {json.dumps(surface)}")
            record["shots_spent"] = shots_spent
            record["theme_wait_ms"] = self.theme_waited_ms - theme_waited_before
            budget = step.get("budget_ms")
            # An open step is held to what a person felt — the press to its own waits being met
            # — and not to the walk's shots and theme switches, which come after it and are
            # reported beside it.
            took = record.get("content_ms") or round((time.monotonic() - began) * 1000)
            record["measured_ms"] = took
            if budget is not None and took > budget:
                # Speed is something a person notices: a step slower than its
                # budget is not walked, whatever it ended up showing.
                raise Failed(f"took {took} ms, over its budget of {budget} ms")
            if self.discover:
                record["targets"] = [
                    {k: t[k] for k in ("name", "identity", "rect") if k in t}
                    for t in targets]
            record["took_ms"] = round((time.monotonic() - began) * 1000)
            record["controls"] = sorted({t["name"] for t in targets
                                         if t.get("name") and drawn(t)
                                         and "/" not in t["name"] and "~" not in t["name"]})
        except Failed as error:
            record["failed"] = str(error)
            if record["failed"].startswith(TIMED_OUT):
                never_came.setdefault(record["failed"][len(TIMED_OUT):], step["id"])
            # Where the time went is the finding of a step over its budget.
            spent = [f"{next(iter(op))} {op['took_ms']} ms" for op in record["ops"]
                     if "took_ms" in op]
            if "shots_ms" in record:
                spent.append(f"shots {record['shots_ms']} ms")
            if spent and "budget" in record["failed"]:
                record["failed"] += f" ({', '.join(spent)})"
            if cut_by is not None:
                record["failed"] += (f" (its waits cut to {CUT_PATIENCE:g} s after step "
                                     f"{cut_by!r} failed)")
            # What it should have typed is unmade, and the steps after it wait less.
            for typed in typed_by(ops, self.variant):
                self.unmade.setdefault(typed, step["id"])
            if patience_cut_by is None:
                patience_cut_by = step["id"]
            record["took_ms"] = record.get("took_ms") or round((time.monotonic() - began) * 1000)
            # What a failed step looks like is the finding: shoot it, and go on.
            # What the app offered instead is the finding too, so a step that
            # cannot be walked says what it was met with.
            try:
                record["shot"] = self.shot(f"{index:02d}-{step['id']}-as-it-was")
            except Failed:
                pass
            try:
                record["offered"] = self.targets()
                record["actions"] = self.actions()
            except Failed as error:
                # What could not be read of the failure is part of the finding: the step said
                # what it met, and this says what a session that stopped answering could not.
                record["failed"] += f"; its offered actions are unread: {error}"
            if self.sidebar_failure is not None:
                record["sidebar_failure"] = self.sidebar_failure
            # The windows a failed step opened stand where the next step looks: they close, so
            # the next step starts from what this one found and fails, if it does, for its own
            # reason rather than this one's.
            try:
                closed = self.close_opened(found_open)
                if closed:
                    record["closed_after_failure"] = closed
            except Failed as error:
                record["failed"] += f"; the windows it opened did not close: {error}"
        self.steps.append(record)
        # An open step says the open a person felt, then what the whole step took: the walk's
        # own shots and theme switches are the difference, and are never the app's.
        notes = []
        if "content_ms" in record:
            notes.append(f"{record['content_ms']} ms to content")
        if "open_ms" in record:
            notes.append(f"{record['open_ms']} ms to first frame")
        if "work_ms" in record:
            notes.append(f"{record['work_ms']} ms of work")
        notes.append(f"{record['took_ms']} ms walked")
        said = ", ".join(notes)
        print(f"  {record['id']}: {'failed — ' + record['failed'] if 'failed' in record else 'walked'}"
              f" ({said})", file=sys.stderr)
        return record

    def walk(self, only: list[str] | None = None) -> dict:
        """Walk the steps in order, or the named steps and their setup, each under the number
        it has in the whole walk."""
        spec = self.spec
        self.shots.mkdir(parents=True, exist_ok=True)
        began = time.monotonic()
        started = 0
        if not self.shared:
            # The runtimes the walk names go in before its apps, as a family's session installs
            # them: an app whose program runs on one has nothing to run on otherwise.
            tapps = self.runtime_tapps() + self.tapps()
            began = time.monotonic()

            def further_devices():
                self.devices = start_devices(spec, self.variant, self.session, self.state,
                                             self.out, apps_of(spec, self.variant), tapps)
            machine, daemon = start_signed_in(
                self.session, self.state, self.out, apps=apps_of(spec, self.variant),
                tapps=tapps, tag=self.variant, env=first_device_env(self.state, spec),
                session_args=session_args_of(spec, self.variant), then=further_devices)
            self.machine = machine
            self.daemon = daemon
            started = round((time.monotonic() - began) * 1000)
            print(f"==> {self.variant}: session up in {started} ms", file=sys.stderr)
        # The walk's own shots are of the light theme and the ones a step asks of the dark theme
        # are named so: the person's appearance starts light, whatever this device starts in (its
        # own default is dark), so every shot shows the theme its name says and every switch to
        # dark is one the window draws. A walk of the shell waits for the shell to wear it before
        # its first shot; an app's window opens in it.
        if self.v.get("id") is None:
            self.switch_shell_theme(False)
        else:
            self.set_dark(False)
        began = time.monotonic()
        self.began_epoch = time.time()
        global patience_cut_by
        patience_cut_by = None
        never_came.clear()
        # What a failed step should have typed, each text by that step.
        self.unmade: dict[str, str] = {}
        try:
            for index, step in steps_in_walk(spec, only):
                self.step(index, step)
        finally:
            patience_cut_by = None
            never_came.clear()
            found = {"variant": self.variant, "app": self.v.get("id") or self.variant,
                     "session_start_ms": started,
                     "walk_ms": round((time.monotonic() - began) * 1000),
                     "steps": self.steps}
            try:
                found["opens"] = self.opens()
            except OSError as error:
                found["opens_unread"] = str(error)
            if self.devices is not None:
                found["devices_ms"] = self.devices.took
                if self.devices.trouble:
                    found["devices_trouble"] = self.devices.trouble
            try:
                if self.discover:
                    found["actions"] = [a for a in self.session.actions("")
                                        if address(a) and self.v.get("id") in (None, a.get("app_id"))]
                    found["state"] = self.session.state_dump()
                    found["windows"] = self.session.windows()
                    if self.devices is not None:
                        found["devices"] = {
                            device: self.on_device(device, lambda: {
                                "actions": [a for a in self.session.actions("") if address(a)],
                                "state": self.session.state_dump(),
                                "windows": self.session.windows()})
                            for device in self.devices.further()}
            except Failed:
                pass
            if self.mail is not None:
                # The provider a step staged is the run's, not the session's: it
                # goes with the walk, and the machine's own files are put back.
                self.mail.stop()
                self.mail = None
            if self.https is not None:
                self.https.stop()
                self.https = None
            if any(step.get("failed") for step in self.steps):
                try:
                    self.diagnose()
                except OSError as error:
                    print(f"  diagnose: {error}", file=sys.stderr)
            if not self.shared:
                if self.devices is not None:
                    self.devices.stop()
                self.session.stop()
                self.machine.stop()
                if self.daemon is not None:
                    self.daemon.stop()
            self.stop_services()
        return found

    def reset(self) -> None:
        """Leave the desktop as a fresh sign-in shows it, for the family's next
        walk: every window closed, nothing over the desktop, no notification
        held, the light theme. Every device of the walk's is left so."""
        if self.devices is not None:
            for device in self.devices.further():
                self.on_device(device, self.reset_one)
        self.reset_one()

    def invoke_listed(self, resource: str, action: str,
                      args: dict | None = None) -> dict | str:
        """Invoke `resource`'s `action` at the provider the person's listing names for it
        now, as an agent looking the action up would: an address stands at the provider
        that answers it, which is not always the session's own (`session:notifications`
        and the surface stack are the session's services'). A refusal is the caller's to
        read, as [`Session.invoke`](real_apps.Session.invoke) answers it."""
        row = until_value(
            f"the action {resource}#{action}",
            lambda: row_for(self.session.actions(action), resource, action),
            30,
        )
        return self.session.invoke_row(row, args)

    def reset_one(self) -> None:
        for _ in range(2):
            try:
                self.session.key("Escape")
            except Failed:
                pass
        # Whatever stands over the desktop is put away by the action that closes a
        # surface, in either shell: a palette a key did not reach, a panel left open.
        try:
            overlays = (self.session.state_dump().get("chrome") or {}).get("overlays") or {}
        except Failed:
            overlays = {}
        for part, shown in overlays.items():
            if not shown:
                continue
            try:
                if part == "search":
                    # The launcher draws search and is the one to close it, not the
                    # session: the shell's search with nothing asked toggles it, as
                    # its key does.
                    self.session.invoke(SHELL, SHELL_RESOURCE, "search", {})
                else:
                    self.invoke_listed("desktop:overlays", "close-surface", {"part": part})
            except Failed as error:
                print(f"  reset: closing {part} was refused: {error}", file=sys.stderr)
        try:
            until_value("nothing to stand over the desktop", lambda: not any(
                ((self.session.state_dump().get("chrome") or {}).get("overlays") or {}).values()), 10)
        except Failed as error:
            print(f"  reset: {error}", file=sys.stderr)
        for window in self.session.windows():
            try:
                self.session.invoke(SHELL, SHELL_RESOURCE, "close-tab", {"tab": str(window["tab"])})
            except Failed:
                pass
        try:
            self.invoke_listed("session:notifications", "clear")
        except Failed:
            pass
        self.set_dark(False)
        until_value("every window to close", lambda: not self.session.windows(), 20)

    def diagnose(self) -> None:
        """What the walk's session was given, where a check reads it: an app the session never
        offered is a question of what it saw of the device's apps, and the session's own log and
        the stores it reads answer it. Only a failed walk keeps it."""
        kept = self.out / "diagnose"
        kept.mkdir(parents=True, exist_ok=True)
        for name, source in (
            ("session.log", self.state / "logs" / "session.log"),
            ("session-out.log", self.out / "logs" / f"session-{self.variant}.log"),
        ):
            try:
                (kept / name).write_bytes(source.read_bytes())
            except OSError:
                pass
        if self.daemon is not None:
            (kept / "daemon-threads.txt").write_text(self.daemon.threads())
        # The session runs the copy of the tools its state holds (`nested-session.sh` stages
        # them), and falls back to the build's own.
        app = next(
            (tool for tool in (self.state / "bin" / "app", BUILD / "bin" / "app")
             if tool.is_file()),
            None,
        )
        if app is None:
            return
        base = {key: value for key, value in os.environ.items()
                if key not in ("TILO_APPS_SYSTEM_DIR", "TILO_APPS_DATA_DIR")}
        # The two stores a session reads: the person's, where a walk's packages go, and the
        # image's, where the build's own apps live; and both, as a session sees them.
        for name, stores in (
            ("apps", {"TILO_APPS_DATA_DIR": str(self.state / "apps")}),
            ("system", {"TILO_APPS_DATA_DIR": str(self.state / "system")}),
            ("both", {"TILO_APPS_DATA_DIR": str(self.state / "apps"),
                      "TILO_APPS_SYSTEM_DIR": str(self.state / "system")}),
        ):
            try:
                listed = subprocess.run(
                    [str(app), "list"], capture_output=True, text=True, timeout=120,
                    env={**base, **stores})
            except (OSError, subprocess.SubprocessError) as error:
                (kept / f"install-{name}.txt").write_text(f"{error}\n")
                continue
            (kept / f"install-{name}.txt").write_text(listed.stdout + listed.stderr)

    def tapps(self) -> list[Path]:
        """The tilolang app's signed package and the packages it is made with, built against
        this state's runtime: `tilolang build` writes each package an app uses beside the app's
        own, and a device installs every one, since the app calls their actions. A walk installs
        them too, or an app that reaches another's actions (Music over the shared player) runs
        nothing when it calls one."""
        out = self.out / "build" / self.variant
        for package in packages_of(self.spec, self.variant):
            build_tapp(package, out, self.state)
        return sorted(out.glob("*.tapp"))

    def runtime_tapps(self) -> list[Path]:
        """The runtime packages this walk's session installs before its apps (see
        [`runtime_tapps`], which a family's shared session calls for every walk it holds)."""
        return runtime_tapps(self.spec.get("runtimes") or [],
                             self.out / "build" / self.variant, self.state)


# --- building ---------------------------------------------------------------------------------

def tilolang_tool() -> Path:
    """The `tilolang` CLI, which builds an app's package into a signed Tilo app:
    the one `TILO_TILOLANG` names (a check's own), the session build's, or the
    tree's debug build (dist/dev/nested-session-build.sh makes one)."""
    for tool in (os.environ.get("TILO_TILOLANG"), BUILD / "bin/tilolang",
                 real_apps.TARGET / "debug/tilolang"):
        if tool and Path(tool).is_file():
            return Path(tool)
    raise Failed("no tilolang tool: dist/dev/nested-session-build.sh builds one, "
                 "or name it with TILO_TILOLANG")


def tapp_name(package: str) -> str:
    """The file `tilolang build` names the package `package`'s app after ([`package_dir`]): the
    last part of its app id (`so.tilo.file-explorer` is `file-explorer.tapp`, though its package
    is `files`)."""
    declared = re.search(r"^app\s+(\S+)", (package_dir(package) / "app.tl").read_text(), re.M)
    return declared.group(1).rsplit(".", 1)[-1] if declared else package


def runtime_tapps(named: list[str], built: Path, state: Path) -> list[Path]:
    """The runtime packages the walk's session installs before its apps: the ones the walk
    names (`runtimes`, such as `bun` for an app whose entrypoint runs on it), sealed here
    from the interpreter tree the walk's need staged (`TILO_WALK_RUNTIME_PACKAGES`) with
    this state's own runtime publisher, the one a device trusts, by the same
    `runtime_package_seal` the image's payload seals them with. Empty for a walk whose apps
    need none."""
    if not named:
        return []
    root = os.environ.get("TILO_WALK_RUNTIME_PACKAGES")
    if not root:
        raise Failed(f"the walk names runtimes but no TILO_WALK_RUNTIME_PACKAGES: {named}")
    identity = runtime_publisher(state)
    tapps = []
    for name in named:
        tree = Path(root) / name
        sealed = built / f"{name}-package"
        tapp = sealed / f"{name}.tapp"
        if not tapp.is_file():
            run(["bash", "-c", '. "$1"/tools/apps/runtime_packages.sh && runtime_package_seal "${@:2}"',
                 "seal", str(REPO), name, str(tree), str(BUILD / "bin/tilo-runtime-bundle"),
                 str(BUILD / "bin"), str(identity), str(sealed)])
        tapps.append(tapp)
    return tapps


def runtime_publisher(state: Path) -> Path:
    """The runtime publisher a session in `state` bakes its runtime with
    (`dist/dev/nested-session.sh`): minted once per state, and the only one this device trusts to
    sign a runtime package."""
    identity = state / "keys" / "publisher.json"
    if not identity.is_file():
        identity.parent.mkdir(parents=True, exist_ok=True)
        run([str(BUILD / "bin/tilo-runtime-bundle"), "key", "generate", "--out", str(identity)])
    return identity


def carries_rust(package: str) -> bool:
    """Whether the package `package` carries a Rust crate (`app ... (rust: "...")`), which only a
    machine holding the crate's dependencies builds."""
    header = (package_dir(package) / "app.tl").read_text().split("\n", 1)[0]
    return re.search(r"\brust:\s*\"", header) is not None


def prebuilt_tapp(package: str) -> Path | None:
    """The signed package `package-build/<package>` built for this walk, when the walk is handed
    that check's output (`TILO_WALK_PACKAGES`, the directory holding `<package>/`)."""
    root = os.environ.get("TILO_WALK_PACKAGES")
    if not root:
        return None
    built = Path(root) / package / f"{tapp_name(package)}.tapp"
    return built if built.is_file() else None


def prebuilt_publishers() -> list[str]:
    """The public keys the packages `package-build` checks built were signed with: each check
    signs with the key of the session state it baked its runtime in, and the walk's device lists
    it as an app publisher of its own, as a device lists its image's."""
    root = os.environ.get("TILO_WALK_PACKAGES")
    if not root:
        return []
    return sorted({path.read_text().strip() for path in Path(root).rglob("publisher")
                   if path.is_file()})


def inspected_package(path: Path, publisher: str, size: int, account=None) -> str:
    """The signed root, as Store's review_bytes reads it. Only the inspector's
    header speaks for the package. The manifest below it is publisher text."""
    prefix = as_account(account) if account is not None else []
    report = run([*prefix, str(BUILD / "bin/tilo-app-package"), "inspect", str(path)])
    header, marker, _ = report.partition("\n--- manifest.toml ---\n")
    roots = re.findall(r"^package-id: tapp:([0-9a-f]{64})$", header, re.M)
    if (not marker or len(roots) != 1 or not re.fullmatch("[0-9a-f]{64}", publisher)
            or re.findall(r"^publisher-identity: (.*)$", header, re.M) != ["ed25519:" + publisher]
            or re.findall(r"^archive-size: (.*)$", header, re.M) != [f"{size} bytes"]
            or re.findall(r"^signature: (.*)$", header, re.M) != ["valid"]
            or re.findall(r"^form: (.*)$", header, re.M) != ["full"]):
        raise Failed("expected a complete package signed by the fixture publisher")
    return roots[0]


def build_tapp(name: str, out: Path, state: Path, *, identity: Path | None = None) -> Path:
    """`tilolang build` the package `name` ([`package_dir`]) against the session's runtime:
    its signed package, which the session installs as an app."""
    built = prebuilt_tapp(name) if identity is None else None
    if built is not None:
        # A package that carries Rust is built where Cargo has its crates, by its own check
        # (`package-build/<path>`), and the walk installs what that check signed: what ships.
        out.mkdir(parents=True, exist_ok=True)
        print(f"==> {name}: the package its check built", file=sys.stderr)
        return Path(shutil.copy2(built, out / built.name))
    if carries_rust(name):
        raise Failed(f"{name} carries Rust, which its own check builds (package-build/{name}): "
                     "the walk names that check's output in TILO_WALK_PACKAGES, and builds no "
                     "Rust in a machine with no network")
    tool = tilolang_tool()
    runtime = (state / "apps/runtimes/.version").read_text().strip()
    print(f"==> tilolang build {name}", file=sys.stderr)
    # `--locked`: a walk builds what is committed, and fails on a stale ids lock or catalogue
    # rather than writing one mid-walk, which the session would see as a package no commit has.
    run([str(tool), "build", "--locked", str(package_dir(name)),
         "--search", str(REPO / "apps/tl"),
         "--out", str(out), "--tilo-runtime", f"tilo-runtime/{runtime}",
         "--identity", str(identity or real_apps.publisher_identity(state))])
    tapp = out / f"{tapp_name(name)}.tapp"
    if not tapp.is_file():
        raise Failed(f"tilolang build made no {tapp}")
    return tapp


def pdf_with_pages(text: str, pages: int = 1) -> bytes:
    """A PDF drawing `text` on each of its `pages` in non-embedded Helvetica, behind a plain
    xref table: the document a reader opens, shows and pages through, made here rather than
    carried in the tree. Object 1 is the catalogue, 2 the page tree, 3 the font, and each
    page then its content stream and its page object, `(4 + 2i, 5 + 2i)` for the `i`th."""
    kids = " ".join(f"{5 + 2 * index} 0 R" for index in range(pages))
    objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        f"<< /Type /Pages /Kids [{kids}] /Count {pages} >>",
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>",
    ]
    for index in range(pages):
        stream = (
            "BT /F1 12 Tf 72 720 Td 14 TL\n"
            f"({text} {index + 1}) Tj T*\n"
            "ET"
        )
        objects.append(f"<< /Length {len(stream)} >>\nstream\n{stream}\nendstream")
        objects.append(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] "
            f"/Resources << /Font << /F1 3 0 R >> >> /Contents {4 + 2 * index} 0 R >>"
        )
    pdf = bytearray(b"%PDF-1.4\n")
    offsets = []
    for number, body in enumerate(objects, 1):
        offsets.append(len(pdf))
        pdf.extend(f"{number} 0 obj\n{body}\nendobj\n".encode())
    xref = len(pdf)
    pdf.extend(f"xref\n0 {len(offsets) + 1}\n0000000000 65535 f \n".encode())
    for offset in offsets:
        pdf.extend(f"{offset:010} 00000 n \n".encode())
    pdf.extend(
        f"trailer\n<< /Size {len(offsets) + 1} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n".encode()
    )
    return bytes(pdf)


def prepare_state(state: Path, apps: str, build: bool,
                  app_publishers: list[str] | None = None) -> None:
    real_apps.prepare(state, apps=apps, built=build,
                      remote=os.environ.get("TILO_NESTED_SESSION_BUILD_EXEC"),
                      app_publishers=app_publishers)


# --- the walk file ----------------------------------------------------------------------------

def step_found(record: dict) -> str:
    """What one step found, in a sentence: what it pressed, how many notes the
    app held, or that the version offers nothing for it."""
    said = []
    for op in record.get("ops") or []:
        found = op.get("found") or {}
        if "pressed" in found:
            said.append(f"pressed {found['pressed']}" if found["pressed"]
                        else "no control for it")
        elif "offered" in found:
            said.append(f"offers {found['offered']}" if found["offered"] else "no control for it")
        elif "count" in found and found["count"] is not None:
            said.append(f"{found['count']} held")
        elif "rows" in found:
            said.append(f"search rows {found['rows']}")
        elif "questions" in found:
            said.append(f"asked {len(found['questions'] or [])} question(s)")
        elif "resolution" in found:
            said.append(f"answered {found['answered']} with {found['resolution']}")
        elif "answered" in found:
            # A read: the action it called, and the values it held the answer to.
            held = ", ".join(f"{path}: {json.dumps(value, ensure_ascii=False)}"
                             for path, value in (found.get("is") or {}).items())
            said.append(f"{found.get('read') or 'the read'} answered{': ' + held if held else ''}")
        elif "actions" in found:
            named = found["actions"]
            if isinstance(named, int):
                said.append(f"{named} actions listed")
            else:
                said.append("actions: " + (", ".join(
                    str(a.get("title")) for a in named) or "none"))
        elif "clicked" in found:
            said.append(f"clicked {found['clicked']}")
        elif "rested_on" in found:
            said.append(f"rested on {found['rested_on']}")
        elif "pressed_ms_after_launch" in found:
            said.append(f"pressed {found['pressed_ms_after_launch']} ms after launch")
    if "open_ms" in record:
        said.append(f"opened in {record['open_ms']} ms ({record.get('open_where', '')})")
    if "failed" in record:
        said.append(f"stopped: {record['failed']}")
    return ", ".join(said)


def write_report(report: dict, out: Path) -> Path:
    """The walk as a page: each step of both versions side by side, its
    snapshots beside each other, and what each one found."""
    variants = [v for v in VARIANTS if v in report["variants"]]
    lines = [f"# {report['walk'].capitalize()}: the same first hour, "
             f"{' and '.join(variants)}", ""]
    for variant in variants:
        walked = report["variants"][variant]
        lines.append(f"- **{variant}**: `{walked['app']}`, its session up in "
                     f"{walked['session_start_ms']} ms")
    lines += ["", "| Step | " + " | ".join(variants) + " | What each found |",
              "|---|" + "---|" * len(variants) + "---|"]
    steps = {v: {step["id"]: step for step in report["variants"][v]["steps"]}
             for v in variants}
    for step in report["steps"]:
        cells = []
        for v in variants:
            record = steps[v].get(step["id"], {})
            shot = record.get("shot")
            dark = record.get("shot_dark")
            cell = f"![]({Path(shot).relative_to(out)})" if shot else "—"
            if dark:
                cell += f" dark: ![]({Path(dark).relative_to(out)})"
            # What the step saw as it ran: the question `answer` answers, shot while it
            # stood on the display.
            for held in record.get("shots_held") or []:
                if held.get("path"):
                    cell += f" asked: ![]({Path(held['path']).relative_to(out)})"
            cells.append(cell)
        found = " / ".join(f"{v}: {step_found(steps[v].get(step['id'], {}))}" for v in variants)
        lines.append(f"| **{step['id']}** — {step['said']} | " + " | ".join(cells)
                     + f" | {found} |")
    lines += ["", f"Opens that started the app, held to {OPEN_BAR_MS} ms from the ask to the frame "
              "that showed its window:", ""]
    for variant in variants:
        for opened in report["variants"][variant].get("opens") or []:
            lines.append(f"- **{variant}** {opened['open']}: {open_words(opened)}")
    lines.append("")
    (out / "walk.md").write_text("\n".join(lines))
    return out / "walk.md"


def open_words(opened: dict) -> str:
    """An open in the words of the walk's page and its verdict: its time against the bar and
    where the time went."""
    if opened.get("unlogged"):
        return "asked for, and the session's launch timings record no open of it"
    where = f"launcher started after {opened['spawn_ms']} ms"
    if "map_ms" in opened:
        where += f", window mapped {opened['map_ms']} ms after that"
    if "ms" not in opened:
        return f"never shown ({where})"
    if "load" in opened:
        where += f"; load {opened['load']} on {opened['cpus']} cores"
        if "steal_pct" in opened:
            where += f", {opened['steal_pct']}% of the CPU taken by the host"
    over = " over the bar" if opened["ms"] > OPEN_BAR_MS else ""
    return f"{opened['ms']} ms{over} ({where})"


def hold_opens(root: Path, out: Path) -> int:
    """The `app-walk/open` check: every open the walks under `root` recorded (each `walk.json`
    their checks kept), one row per app and open, held to the open bar. Writes the rows as a page
    (`opens.md`) and as data (`opens.json`) into `out`; 1 when an open is over the bar, was never
    shown, or a walk could not read its session's launch timings."""
    rows = []
    unread = []
    for path in sorted(root.glob("**/walk.json")):
        if out in path.parents:
            continue
        report = json.loads(path.read_text())
        for variant, walked in (report.get("variants") or {}).items():
            if "opens_unread" in walked:
                unread.append(f"{report['walk']} {variant}: the session's launch timings could not "
                              f"be read: {walked['opens_unread']}")
            for opened in walked.get("opens") or []:
                rows.append({"walk": report["walk"], "variant": variant, "app": walked["app"],
                             **opened})
    slow = [row for row in rows if row.get("ms", OPEN_BAR_MS + 1) > OPEN_BAR_MS]
    lines = [f"# Opens against the {OPEN_BAR_MS} ms bar", "",
             "From asking for an app to the frame that shows its window, in each walk that opened "
             "it: the cold open, and each open after the app was quit.", "",
             "| App | Version | Open | Time | Where it went |", "|---|---|---|---|---|"]
    for row in sorted(rows, key=lambda r: (r["app"], r["variant"], r["open"] != "cold")):
        time_cell = f"{row['ms']} ms" if "ms" in row else "never shown"
        lines.append(f"| {row['app']} | {row['variant']} | {row['open']} | {time_cell} | "
                     f"{open_words(row)} |")
    lines += ["", *[f"- {line}" for line in unread], ""]
    out.mkdir(parents=True, exist_ok=True)
    (out / "opens.md").write_text("\n".join(lines))
    (out / "opens.json").write_text(json.dumps(rows, indent=1) + "\n")
    for row in rows:
        print(f"{'SLOW-OPEN' if row in slow else 'open'} {row['app']} {row['variant']} "
              f"{row['open']}: {open_words(row)}", file=sys.stderr)
    for line in unread:
        print(f"SLOW-OPEN {line}", file=sys.stderr)
    if not rows and not unread:
        print("FAIL: no walk under it recorded an open", file=sys.stderr)
        return 1
    return 1 if slow or unread else 0


def attached_session(given: Path) -> Session:
    """The session already running that `given` names, a ready file or the state directory holding
    one (`cargo headless` keeps target/headless/ready.json): a walk in it starts nothing and
    stops nothing, and its apps are the ones the session installed."""
    ready = given / "ready.json" if given.is_dir() else given
    try:
        said = json.loads(ready.read_text())
    except (OSError, ValueError):
        raise Failed(f"no running session at {given}: start one with `cargo headless &`")
    if not Path(said.get("control", "")).exists():
        raise Failed(f"the session at {given} has stopped: start it again with `cargo headless &`")
    session = Session(Path(said["state"]), ready=said)
    if said.get("store"):
        session.store = Path(said["store"])
    if said.get("pid"):
        # A step's work is read from the session's own tree, as a walk of one it started does.
        session.work_root = int(said["pid"])
    return session


def steps_through_last_timed(spec: dict) -> list[str]:
    """The steps a walk must run to reach every guarded one, in order: its steps from the first
    through the last the walk marks `timed`. The steps before a guarded step set the state it is
    walked in and are not held to times of their own; a walk that marks none has nothing to time.
    """
    last = max((index for index, step in enumerate(spec["steps"]) if step.get("timed")),
               default=None)
    if last is None:
        raise Failed(f"the walk {spec.get('app', '')} guards no step: mark the steps it holds to "
                     "time with `\"timed\": true`")
    return [step["id"] for step in spec["steps"][:last + 1]]


def load_walk(name: str | None, path: str | None = None) -> tuple[Path, dict]:
    """The walk `name` names under app-walks/, or the file `path` names: a walk
    being written for an app whose steps are not settled yet."""
    if path:
        at = Path(path)
        if not at.is_file():
            raise Failed(f"no walk file at {at}")
        return at, json.loads(at.read_text())
    at = WALKS / f"{name}.json"
    if not at.is_file():
        raise Failed(f"no walk named {name}: {at} is not there")
    return at, json.loads(at.read_text())


# --- what a lane compares ---------------------------------------------------------------------

BASELINES = WALKS / "baseline"
# A step is slower in a way a person notices when it takes twice as long and a
# second more: below that, a shared build node's load moves it as much.
SLOWER_FACTOR = 2.0
SLOWER_MARGIN_MS = 1000
# The work a step did is held the same way, but a busy node moves it far less than it moves the
# wall clock: a step is slower when it did twice the work and WORK_MARGIN_MS more.
WORK_MARGIN_MS = 150


def unwalked(found: dict) -> list[dict]:
    """The steps of a walk that did not walk: each one fails the check. Nothing
    excuses one, a baseline from main included: a failure main shares stays red
    and claimed, where its fix and its getting worse are both seen. The baseline
    only says which failures are new (`compare`), what main published and how
    long each step took there."""
    return [{"version": variant, "step": step_id, "why": step.get("failed") or "not walked"}
            for variant, report in found.get("versions", {}).items()
            for step_id, step in report.get("steps", {}).items()
            if not step.get("walked")]


def rebaseline(found: dict, before: dict | None) -> dict:
    """The baseline main's newest run makes, beside the one it replaces: what it
    found, except that a step's time is the slowest main has shown for it. One
    run on a shared node can open an app in a second and the next in five, so a
    single quick run would make the next ordinary one read as slower; the
    slowest of main's runs is what a change is held to. The work a step did is
    kept the same way, though a busy node moves it far less than the wall clock."""
    if not before:
        return found
    merged = json.loads(json.dumps(found))
    for variant, now in merged.get("versions", {}).items():
        was = (before.get("versions") or {}).get(variant) or {}
        for step_id, step in (now.get("steps") or {}).items():
            old = (was.get("steps") or {}).get(step_id) or {}
            if step.get("walked") and old.get("walked"):
                for key in ("took_ms", "work_ms", "waited_ms"):
                    if key in step or key in old:
                        step[key] = max(step.get(key) or 0, old.get(key) or 0)
    return merged


def summary(report: dict) -> dict:
    """What a walk found, as the baseline keeps it: per version, per step,
    whether it was walked, how long it took, and the controls drawn after it.
    No snapshot and no absolute path: the shots stay in the run's outputs."""
    return {
        "walk": report["walk"],
        "live": report.get("live"),
        "commit": report.get("commit"),
        "versions": {
            variant: {
                "session_start_ms": found.get("session_start_ms"),
                "walk_ms": found.get("walk_ms"),
                "steps": {
                    step["id"]: {
                        "walked": "failed" not in step,
                        "took_ms": step.get("took_ms"),
                        # What a person waited, what the step's processes ran and waited for a
                        # core, and the walk's own shots: `compare` holds a step to its work and
                        # never to the shots.
                        **{key: step[key]
                           for key in ("timed", "measured_ms", "work_ms", "waited_ms",
                                       "shots_ms", "theme_wait_ms")
                           if key in step},
                        **({"failed": step["failed"]} if "failed" in step else {}),
                        **({"controls": step["controls"]} if "controls" in step else {}),
                        **({"catalogue": step["catalogue"]} if "catalogue" in step else {}),
                    }
                    for step in found["steps"]
                },
            }
            for variant, found in report["variants"].items()
        },
    }


MOVED = WALKS / "moved.json"
STEPS_MOVED = WALKS / "steps-moved.json"

#: The walk directory's own tables: they are not walks, and no listing takes them for one.
TABLES = frozenset({MOVED, STEPS_MOVED})


def moved() -> dict:
    """Where each capability that left its place lives now: `{"<app> <kind>#<op>":
    {"to": "<app> <kind>#<op>", "description": "<what it does now>", "test":
    "<path>:<line>"}}`, written by the change that moves or deletes it (core.md,
    "The rule for every piece"). A key with `*` names every capability it matches,
    moved alike."""
    return json.loads(MOVED.read_text()) if MOVED.is_file() else {}


def steps_moved() -> dict:
    """Where each walk step whose app was replaced is walked now: `{"<old step id>":
    {"to": "<new step id>"}}`. A step found under its new name walked is what the
    old one asks for; the new step's own controls are never held to the old app's."""
    return json.loads(STEPS_MOVED.read_text()) if STEPS_MOVED.is_file() else {}


def moved_place(elsewhere: dict, key: str) -> dict | None:
    """Where the capability `key` lives now, by its own entry or one whose pattern it matches."""
    if key in elsewhere:
        return elsewhere[key]
    return next((place for pattern, place in elsewhere.items()
                 if "*" in pattern and fnmatch.fnmatchcase(key, pattern)), None)


def narrow_summary(found: dict, only: list[str] | None) -> dict:
    """A walk's summary narrowed to the steps a run names, for a run that walked only those:
    each version keeps the steps it named, so a step the run did not walk is not held to the
    baseline and read as a regression. A run that names no step is the whole summary."""
    if only is None:
        return found
    narrowed = json.loads(json.dumps(found))
    for variant in narrowed.get("versions", {}).values():
        variant["steps"] = {step_id: step for step_id, step in variant["steps"].items()
                            if step_id in only}
    return narrowed


def compare(now: dict, before: dict, timing: bool = False) -> dict:
    """What a person would miss in `now` that `before` had, both summaries.

    Each version walked now is held to the same version before; a version that
    did not exist before (the tilolang shell, the port that replaced a Rust app)
    is held to what a person got then — the baseline's live version. A step
    walked before and not now is a regression. Controls drawn before and gone
    now are listed beside them, for the person reading the shots; across two
    versions they are named differently, so they are listed only between runs
    of the same version.

    A step's time is judged only for the walks that guard it (`timing`, the
    `app-walk-timing` check), and only for the steps the walk marks `timed`:
    an ordinary walk records every step's time as information and never fails
    on one. A guarded step is held to the work the app's own processes did for
    it, never to the wall clock around the walk's presses and looks: a shared
    node's clock is mostly the time those processes waited for a core. A guard
    whose work this run or the baseline did not measure fails rather than
    passing unseen."""
    regressions: list[dict] = []
    gone: list[dict] = []
    elsewhere = moved()
    held: dict = {}
    pairs = []
    for variant in now["versions"]:
        against = variant if variant in before["versions"] else before.get("live")
        if against in before["versions"]:
            pairs.append((variant, against))
    # The version a person got is gone (the Rust shell or app deleted): what is
    # live now answers for it too, or what it gave would leave unheard.
    was_live = before.get("live")
    if was_live in before["versions"] and was_live not in now["versions"] and now["versions"]:
        heir = now.get("live") if now.get("live") in now["versions"] else sorted(now["versions"])[0]
        if (heir, was_live) not in pairs:
            pairs.append((heir, was_live))
    for variant, against in pairs:
        found = now["versions"][variant]
        held.setdefault(variant, against)
        base = before["versions"][against]["steps"]
        for step_id, was in base.items():
            if not was.get("walked"):
                continue
            step = found["steps"].get(step_id)
            where = {"version": variant, "against": against, "step": step_id}
            if step is None:
                # A step whose app was replaced is walked under the name it has now
                # (`app-walks/steps-moved.json`): what the person did there is the
                # same step, so its walking is what this one asks for, and the new
                # step's own content is not held to the old app's controls.
                renamed = steps_moved().get(step_id)
                if renamed is not None and found["steps"].get(renamed["to"], {}).get("walked"):
                    continue
                why = "the walk no longer has this step"
                if renamed is not None:
                    why = f"the walk no longer has this step, and {renamed['to']} did not walk"
                regressions.append({**where, "why": why})
                continue
            if not step.get("walked"):
                regressions.append({**where, "why": f"walked before, now: {step.get('failed')}"})
                continue
            # A guarded step is held to the work the app's own processes did for it. The wall
            # clock is not the guard: on a shared node it is mostly the time those processes
            # waited for a core, and the walk's own presses and looks, neither of which is the
            # app's work. A run that did not measure the work, or a baseline recorded before the
            # walk kept it, fails the guard rather than passing unseen.
            if timing and step.get("timed"):
                if not (was.get("work_ms") or 0):
                    regressions.append({**where, "why": "the baseline holds no work for this "
                                        "guarded step: record the walk's baseline again"})
                elif "work_ms" not in step:
                    regressions.append({**where, "why": "the app's work for this guarded step "
                                        "was not measured"})
                else:
                    took, took_before = step["work_ms"], was["work_ms"]
                    slower = max(took_before * SLOWER_FACTOR, took_before + WORK_MARGIN_MS)
                    if took > slower:
                        said = f"slower: {took} ms of work, was {took_before} ms"
                        if "measured_ms" in step or "measured_ms" in was:
                            said += (f" (the step took {step.get('measured_ms') or 0} ms, was "
                                     f"{was.get('measured_ms') or 0} ms)")
                        regressions.append({**where, "why": said})
            if "catalogue" in was:
                have = set(step.get("catalogue") or {})
                for key in sorted(set(was["catalogue"]) - have):
                    place = moved_place(elsewhere, key)
                    if place is None or (place.get("to") in was["catalogue"] and place["to"] not in have):
                        regressions.append({**where, "why": f"capability gone: {key} "
                                            f"({was['catalogue'][key].get('label')}), and "
                                            "app-walks/moved.json names no place for it"})
            if against == variant:
                missing = sorted(set(was.get("controls") or []) - set(step.get("controls") or []))
                if missing:
                    gone.append({**where, "controls": missing})
    fixed = [{"version": v, "step": sid}
             for v, against in held.items()
             for sid, step in now["versions"][v]["steps"].items()
             if step.get("walked")
             and not before["versions"][against]["steps"].get(sid, {}).get("walked", False)]
    return {"walk": now["walk"], "held_to": held, "baseline_commit": before.get("commit"),
            "regressions": regressions, "controls_gone": gone,
            "now_walked": fixed}


def write_comparison(comparison: dict, out: Path) -> Path:
    lines = [f"# {comparison['walk']}: against the baseline of {comparison.get('baseline_commit')}",
             ""]
    for variant, against in comparison["held_to"].items():
        lines.append(f"- **{variant}** held to the baseline's **{against}**")
    lines += ["", f"## Regressions ({len(comparison['regressions'])})", ""]
    lines += [f"- {r['version']} `{r['step']}`: {r['why']}" for r in comparison["regressions"]] \
        or ["None."]
    lines += ["", "## Controls drawn before and not now (same version; read the shots)", ""]
    lines += [f"- {g['version']} `{g['step']}`: {', '.join(g['controls'])}"
              for g in comparison["controls_gone"]] or ["None."]
    lines += ["", "## Walked now and not before", ""]
    lines += [f"- {f['version']} `{f['step']}`" for f in comparison["now_walked"]] or ["None."]
    (out / "compare.md").write_text("\n".join(lines) + "\n")
    return out / "compare.md"


def write_side_by_side(now_dir: Path, base_dir: Path | None, out: Path) -> Path:
    """One page for a lane: each step with the baseline's shots (the version a
    person got on main) beside this tree's, per version, and the comparison the
    check made. Shots are linked where the outputs were brought back to."""
    now = json.loads((now_dir / "walk.json").read_text())
    base = json.loads((base_dir / "walk.json").read_text()) if base_dir else None

    def shots_of(report: dict, root: Path, variant: str) -> dict:
        found = {}
        for step in report["variants"].get(variant, {}).get("steps", []):
            cells = []
            for key in ("shot", "shot_dark"):
                if step.get(key):
                    # The run's own path names where it was written on its node:
                    # the same file under the folder its outputs came back to.
                    rel = Path(step[key]).parts
                    at = rel[rel.index("shots"):] if "shots" in rel else rel[-1:]
                    cells.append(f"![]({Path(os.path.relpath(root, out), *at)})")
            # The other shots the step took as it ran (`answer` shoots the question it
            # answers): each is evidence of what the person saw at that moment.
            for held in step.get("shots_held") or []:
                path = held.get("path")
                if not path:
                    continue
                rel = Path(path).parts
                at = rel[rel.index("shots"):] if "shots" in rel else rel[-1:]
                cells.append(f"![]({Path(os.path.relpath(root, out), *at)})")
            mark = "" if "failed" not in step else f" **not walked:** {step['failed']}"
            found[step["id"]] = " ".join(cells) + mark
        return found

    variants = list(now["variants"])
    base_live = (base or {}).get("live")
    columns = ([f"main ({base_live})"] if base else []) + [f"now ({v})" for v in variants]
    lines = [f"# {now['walk']}: main beside this tree", ""]
    compare_md = now_dir / "compare.md"
    if compare_md.is_file():
        lines += [compare_md.read_text().replace("# ", "## ", 1), ""]
    lines += ["| Step | " + " | ".join(columns) + " |", "|---|" + "---|" * len(columns)]
    base_cells = shots_of(base, base_dir, base_live) if base else {}
    now_cells = {v: shots_of(now, now_dir, v) for v in variants}
    for step in now["steps"]:
        row = [base_cells.get(step["id"], "—")] if base else []
        row += [now_cells[v].get(step["id"], "—") for v in variants]
        lines.append(f"| **{step['id']}**: {step['said']} | " + " | ".join(row) + " |")
    (out / "index.md").write_text("\n".join(lines) + "\n")
    return out / "index.md"


def commit_of_tree() -> str | None:
    """The commit the walked tree is at, where it is a git checkout."""
    try:
        return run(["git", "-C", str(REPO), "rev-parse", "HEAD"]).strip() or None
    except Exception:
        return None


def family_of(name: str) -> list[tuple[Path, dict]]:
    """The walks of the family `name`, in the order they run: the files whose
    `family` names it, by their `order` (a walk that locks the screen runs last)
    and then by name. Empty when no walk names that family."""
    found = []
    for path in sorted(WALKS.glob("*.json")):
        if path in TABLES:
            continue
        spec = json.loads(path.read_text())
        if spec.get("family") == name:
            found.append((spec.get("order", 50), path.stem, path, spec))
    return [(path, spec) for _order, _name, path, spec in sorted(found, key=lambda f: f[:2])]


def checks() -> list[str]:
    """What t runs, one check each: every family, and every walk in none."""
    names = set()
    for path in WALKS.glob("*.json"):
        if path in TABLES:
            continue
        spec = json.loads(path.read_text())
        names.add(spec.get("family") or path.stem)
    return sorted(names)


def walks() -> list[str]:
    return sorted(path.stem for path in WALKS.glob("*.json") if path not in TABLES)


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Walk an app's first hour in each version its step file names.")
    parser.add_argument("app", nargs="?", help="the walk's name under app-walks/ (notes)")
    parser.add_argument("--list", action="store_true", help="print the walks there are")
    parser.add_argument("--only", choices=VARIANTS, help="walk one version alone")
    parser.add_argument("--out", type=Path, help="where the shots, logs and walk.json go")
    parser.add_argument("--file", help="a walk file to read instead of app-walks/APP.json")
    parser.add_argument("--only-walk", metavar="WALK",
                        help="walk one of the family's walks, by its step file's name")
    parser.add_argument("--state", type=Path,
                        help="where each version's session state goes (default: under --out)")
    parser.add_argument("--build", action="store_true",
                        help="build the session and its apps first")
    parser.add_argument("--keep", action="store_true", help="leave the session running")
    parser.add_argument("--session", type=Path, metavar="READY",
                        help="walk in a session already running (its ready file, or a state "
                             "directory holding one: `cargo headless`'s target/headless) instead "
                             "of starting one, and leave it running; one version, tl by default")
    parser.add_argument("--step", action="append", metavar="ID",
                        help="walk this step and its declared prerequisites (repeatable), after "
                             "the walk's setup: the steps the app-walk check's run names arrive "
                             "this way, and with --session one step's shot lands in seconds")
    parser.add_argument("--timed", action="store_true",
                        help="the timed check: walk the steps through each walk's last guarded "
                             "one, and hold only the guarded steps to the work their app's "
                             "processes did (never the wall clock). An ordinary walk records "
                             "every step's time as information and fails on none of them")
    parser.add_argument("--discover", action="store_true",
                        help="keep every step's controls in walk.json, while writing a walk")
    parser.add_argument("--compare", nargs="?", const="", metavar="BASELINE",
                        help="hold the walk to a baseline (default: app-walks/baseline/WALK.json)"
                             " and exit 1 on a regression")
    parser.add_argument("--write-baseline", action="store_true",
                        help="write this run's summary as app-walks/baseline/WALK.json")
    parser.add_argument("--side-by-side", type=Path, metavar="NOW",
                        help="write OUT/index.md from a run's outputs (scripts/headless-examples/walk.sh)")
    parser.add_argument("--baseline-dir", type=Path,
                        help="with --side-by-side: the baseline run's outputs")
    parser.add_argument("--opens", type=Path, metavar="WALKS",
                        help="hold every open the walks under WALKS recorded to the open bar, "
                             f"{OPEN_BAR_MS} ms, writing opens.md to --out (the app-walk/open check)")
    options = parser.parse_args()
    if options.opens:
        return hold_opens(options.opens.resolve(), (options.out or Path.cwd()).resolve())
    if options.side_by_side:
        out = (options.out or Path.cwd()).resolve()
        print(write_side_by_side(options.side_by_side.resolve(),
                                 options.baseline_dir.resolve() if options.baseline_dir else None,
                                 out))
        return 0
    if options.list:
        print("\n".join(walks()))
        return 0
    if not options.app and not options.file:
        parser.error("name a walk (--list shows them)")

    try:
        name = options.app
        one = None
        if options.only_walk and not options.file:
            # One walk of a family, by its own step file: a job that read every walk in the family
            # would rerun when any other app's walk changed, so each walk is a check of its own
            # (t.toml's app-walk/apps/{walk}) and reads only what it walks.
            path = WALKS / f"{options.only_walk}.json"
            if path.is_file() and path not in TABLES:
                spec = json.loads(path.read_text())
                if spec.get("family") == name:
                    one = (path, spec)
        if one is not None:
            # The family stands as this walk: its sessions start as a family's do, and its report
            # goes under the walk's own name.
            family = walked = [one]
        else:
            family = [] if options.file else family_of(name)
            if family:
                walked = family
                if options.only_walk:
                    walked = [(path, spec) for path, spec in walked
                              if path.stem == options.only_walk]
                    if not walked:
                        raise Failed(f"the {name} family has no walk {options.only_walk!r}")
            elif options.only_walk and not options.file:
                # A walk of no family, named in place of the check's own (`--input walk=` on
                # app-walk/passwords): the step file it names, walked alone as the check's.
                path = WALKS / f"{options.only_walk}.json"
                if not path.is_file() or path in TABLES:
                    raise Failed(f"no walk {options.only_walk!r}: {path} is not a walk")
                spec = json.loads(path.read_text())
                if spec.get("family"):
                    raise Failed(f"the walk {options.only_walk!r} is one of the "
                                 f"{spec['family']} family: its family's check walks it")
                walked = [(path, spec)]
            else:
                path, spec = load_walk(options.app, options.file)
                name = name or path.stem
                walked = [(path, spec)]
        out = (options.out or HERE.parents[1] / "target" / "app-walk" / name).resolve()
        out.mkdir(parents=True, exist_ok=True)
        if options.build:
            real_apps.build(apps=" ".join(sorted({a for _p, spec in walked for v in VARIANTS
                                                  if v in spec for a in apps_of(spec, v).split()})))
        # Each walk's versions still in the tree: a native app that was deleted in the change
        # its tilolang version took over leaves only its `tl` entry, and is walked alone.
        # A session already running is one version's: the tilolang one, unless --only names the
        # other.
        attached = attached_session(options.session) if options.session else None
        only = options.only or ("tl" if attached is not None else None)
        named = {path.stem: [v for v in VARIANTS if v in spec and present(spec, v)
                             and only in (None, v)]
                 for path, spec in walked}
        for path, spec in walked:
            if not [v for v in VARIANTS if v in spec and present(spec, v)]:
                raise Failed(f"the walk names no version still in the tree: {path}")
        if options.step and options.timed:
            raise Failed("--timed walks the steps through each walk's last guarded one, and "
                         "--step names its own: give one of them")
        if options.step:
            check_step_names(walked, options.step)
        # Resolve before any session starts. Hold setup to the same baseline as named steps,
        # even when a required step fails to run.
        walked_only_of = {}
        for path, spec in walked:
            only_steps = steps_through_last_timed(spec) if options.timed else options.step
            plan = steps_in_walk(spec, only_steps)
            walked_only_of[path.stem] = (
                [step["id"] for _, step in plan] if only_steps is not None else None)
        reports = {path.stem: {
            "walk": path.stem, "file": str(path), "variants": {},
            "live": live_of(spec, [v for v in VARIANTS if v in spec and present(spec, v)]),
            "commit": commit_of_tree(),
            "steps": [{"id": st["id"], "said": st["said"]} for st in spec["steps"]]}
            for path, spec in walked}
        out_of = {path.stem: (out / path.stem if family else out) for path, _spec in walked}
        for variant in VARIANTS:
            mine = [(path, spec) for path, spec in walked if variant in named[path.stem]]
            if not mine:
                continue
            # Each version walks on a session of its own: one desktop's notes are its own,
            # and the two versions must not meet in a search or a window. A family's walks
            # share that session: it starts once, and each walk begins where a reset left it.
            state = ((options.state or out) / f"state-{variant}").resolve()
            apps = " ".join(sorted({a for _p, spec in mine for a in apps_of(spec, variant).split()}))
            if attached is None:
                prepare_state(state, apps, build=False)
            else:
                state = attached.state
            first = mine[0][1]
            session = attached
            devices = None
            machine = None
            daemon = None
            started = 0
            if family and attached is None:
                packages = []
                for _p, spec in mine:
                    for package in packages_of(spec, variant):
                        if package not in packages:
                            packages.append(package)
                runtimes = []
                for _p, spec in mine:
                    for name in spec.get("runtimes") or []:
                        if name not in runtimes:
                            runtimes.append(name)
                for package in packages:
                    build_tapp(package, out / "build" / variant, state)
                # Every package the builds wrote, the packages the apps are made with among
                # them: a device installs each one, so a family's session does too.
                tapps = runtime_tapps(runtimes, out / "build" / variant, state) + sorted(
                    (out / "build" / variant).glob("*.tapp"))
                session = Session(state)
                began = time.monotonic()

                def further_devices():
                    nonlocal devices
                    devices = start_devices(first, variant, session, state, out, apps, tapps)
                machine, daemon = start_signed_in(
                    session, state, out, apps=apps, tapps=tapps, tag=variant,
                    env=first_device_env(state, first),
                    session_args=session_args_of(first, variant), then=further_devices)
                started = round((time.monotonic() - began) * 1000)
                print(f"==> {name}: the {variant} session up in {started} ms", file=sys.stderr)
            try:
                for index, (path, spec) in enumerate(mine):
                    print(f"==> {path.stem}: walking the {variant} version", file=sys.stderr)
                    walk = Walk(spec, variant, out_of[path.stem], state,
                                discover=options.discover, session=session, devices=devices,
                                machine=machine)
                    found = walk.walk(only=walked_only_of[path.stem])
                    if family:
                        found["session_start_ms"] = started
                    reports[path.stem]["variants"][variant] = found
                    print(f"==> {path.stem} ({variant}): {found['walk_ms']} ms", file=sys.stderr)
                    if session is not None and index + 1 < len(mine):
                        try:
                            walk.reset()
                        except Failed as error:
                            print(f"  reset after {path.stem} fell short: {error}", file=sys.stderr)
            finally:
                if devices is not None:
                    devices.stop()
                if session is not None and attached is None:
                    session.stop()
                if machine is not None:
                    machine.stop()
                if daemon is not None:
                    daemon.stop()
        verdict = 0
        printed = []
        for walk_name, report in reports.items():
            where = out_of[walk_name]
            where.mkdir(parents=True, exist_ok=True)
            (where / "walk.json").write_text(json.dumps(report, indent=1))
            found = summary(report)
            (where / "summary.json").write_text(json.dumps(found, indent=1) + "\n")
            report_path = write_report(report, where)
            if options.write_baseline:
                BASELINES.mkdir(exist_ok=True)
                kept = BASELINES / f"{walk_name}.json"
                before = json.loads(kept.read_text()) if kept.is_file() else None
                kept.write_text(json.dumps(rebaseline(found, before), indent=1) + "\n")
            comparison_path = None
            if options.compare is not None:
                at = Path(options.compare) if options.compare else BASELINES / f"{walk_name}.json"
                if options.compare and not at.is_file():
                    raise Failed(f"no baseline at {at}")
                if at.is_file():
                    comparison = compare(found, narrow_summary(json.loads(at.read_text()),
                                                               walked_only_of.get(walk_name)),
                                         timing=options.timed)
                    (where / "compare.json").write_text(json.dumps(comparison, indent=1) + "\n")
                    comparison_path = write_comparison(comparison, where)
                    for regression in comparison["regressions"]:
                        print(f"REGRESSION {walk_name} {regression['version']} {regression['step']}: "
                              f"{regression['why']}", file=sys.stderr)
                    verdict = verdict or (1 if comparison["regressions"] else 0)
                new = {(r["version"], r["step"]) for r in comparison["regressions"]} \
                    if at.is_file() else set()
                failed = [s for s in unwalked(found) if (s["version"], s["step"]) not in new]
                for step in failed:
                    print(f"FAILED {walk_name} {step['version']} {step['step']}: {step['why']}",
                          file=sys.stderr)
                verdict = verdict or (1 if failed else 0)
            times = {v: f.get("walk_ms") for v, f in report["variants"].items()}
            print(f"==> {walk_name}: walked in {times} ms", file=sys.stderr)
            printed.append({"walk": str(where / "walk.json"), "report": str(report_path),
                            "compare": str(comparison_path) if comparison_path else None,
                            "walk_ms": times})
        print(json.dumps(printed if family else printed[0]))
        return verdict
    except Failed as error:
        print(f"FAIL: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
