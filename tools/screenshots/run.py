#!/usr/bin/env python3
"""Screenshots of every first-party app in realistic situations, headless.

Each app's plan (`tools/screenshots/<app>.toml`) lists situations: a name, a
one-line description, and the steps that set the situation up (`invoke` a
published action by resource and action, `bind` its answer for later steps;
`press` a control by the name a person reads it by, or by what it does;
`search` what the app holds, in the system's search scoped to it), with dates
written relative to the day of the run (`${TODAY+1}`, `${MON+2}`: this week's
Wednesday). No pointer or keyboard steps: a situation is reached through the
app's resources and actions, or through the controls its window offers by name
— the same addresses a walk presses — never by a point on a picture. An app
without a plan gets one situation, the window as it opens. An app that shows
the machine it runs on (its journal, its processes, its drives, the person's
home) is built from one of its own scenarios instead: each of its situations
names one (`scenario`), and the session fills the app from it. A plan may also
stage the machine's journal (`[[journal]]`): the entries are written where the
session reads the journal in place of the machine's own journal, so a picture
of Logs shows what the plan wrote and never the machine the shots run on.

Every picture is taken from a real headless Tilo session, started the way a
person's login starts one (`scripts/headless-examples/real_apps.py`, the
harness the app walks use): the app is installed as a signed package, opened
through the session's launcher, and its situations are driven through the
session's own dispatch, as a person's are — so what a capture shows is what the
app reaches when the person is at it, and an author-only record is the
person's. Each situation gets a session of its own, at each viewport the
session starts at (the wide 1280x800, the compact 420x800, and any its plan
names: `sizes = ["large"]`, 2560x1440), so no picture shows another
situation's data. The theme is switched through the person's settings, and each
picture is the app's own window, cropped from the session's frame where the
shell drew it.

Each app's directory gets a `manifest.json` naming its situations and pictures,
`resources.json`, the actions the app offers after the first situation, and
`inspect.json`, the window the first situation laid out with what each control
says to assistive technology. `summary.json` at the top lists every failure,
with the end of its session's log; the exit status is 1 when there is one.

Usage:
  tools/screenshots/run.py --out DIR [--apps "tl-tasks tl-chat ..."] [--jobs N]

`--out` is where the pictures and reports go. `TILO_NESTED_SESSION_BUILD` names
the session build (`dist/dev/nested-session-build.sh`), as the app walks' checks
hand it over.
"""

from __future__ import annotations

import argparse
import base64
import concurrent.futures
import datetime
import json
import os
import re
import shutil
import sys
import tempfile
import threading
import time
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
PLANS = Path(__file__).resolve().parent
sys.path.insert(0, str(REPO / "scripts" / "headless-examples"))
# The one way a check gets a desktop with the tree's apps: the session the app
# walks start, and the tools that act in it.
import real_apps  # noqa: E402
from real_apps import Failed, Session, address  # noqa: E402

THEMES = ("dark", "light")
VIEWPORTS = {"wide": (1280, 800), "compact": (420, 800)}
# Sizes a plan adds for its app (`sizes = ["large"]`): a window maximised on
# a 1440p-class display, where a page laid out for a laptop can strand a
# narrow strip of small text in empty space.
EXTRA_VIEWPORTS = {"large": (2560, 1440)}
# What the shell's desktop keeps around a maximised window: its margins, left and right, above
# and below. A session starts this much larger than a plan's viewport so the window it maximises
# is the viewport itself.
DESKTOP_MARGINS = (64, 16)
# One session: start, the plan's steps, the pictures and the close. A run past
# this is stuck (waiting on a service a fresh session does not have), and is
# reported as such rather than holding the whole runner.
RUN_SECONDS = 240
# Steps a plan may use: the action-driven and control-driven part of the grammar.
ALLOWED_STEPS = {"invoke", "press", "search", "wait_for_named"}

# The person's settings, kept by the session's settings provider whether the app
# that shows them is open or not: the appearance every app draws, and the action
# that changes it.
SETTINGS = "tilo.settings"
APPEARANCE = "settings/appearance"
# The shell's own search, scoped to the app a plan names.
SHELL = "so.tilo.session"
SHELL_RESOURCE = "desktop:shell"

# Dates in a plan relative to the day the shots are taken, so a calendar
# week or an agenda shows its content whenever the runner runs:
# `${TODAY}`, `${TODAY+3}`, `${MON+2}` (this week's Wednesday), `${MON-7}`.
DATE_TOKEN = re.compile(r"\$\{(TODAY|MON)([+-]\d+)?\}")


def resolve_dates(value, today: datetime.date):
    if isinstance(value, str):
        def date(match):
            base = today if match.group(1) == "TODAY" else today - datetime.timedelta(days=today.weekday())
            return (base + datetime.timedelta(days=int(match.group(2) or 0))).isoformat()
        return DATE_TOKEN.sub(date, value)
    if isinstance(value, list):
        return [resolve_dates(item, today) for item in value]
    if isinstance(value, dict):
        return {key: resolve_dates(item, today) for key, item in value.items()}
    return value


@dataclass
class Situation:
    name: str
    title: str
    steps: list = field(default_factory=list)
    # The app's own scenario the session fills it from (`"scenario"`): an app
    # that shows the machine it runs on refuses to be built from the machine,
    # so its pictures show made-up data.
    scenario: str | None = None


@dataclass
class Plan:
    app: str
    app_id: str
    kind: str
    directory: str | None
    situations: list
    # What the person already has in their home before the app opens:
    # files (`[[file]]`: path, and text or base64 for what is not text) and
    # git repositories (`[[repository]]`: path, commits of message and files,
    # branches, uncommitted changes). Steps name them under `${HOME}`.
    files: list = field(default_factory=list)
    repositories: list = field(default_factory=list)
    # This session's journal, as a plan stages it (`[[journal]]`: how many minutes before the run
    # it was written, its severity, unit, program and message): the session reads the fixture in
    # place of the machine's own journal, so a picture of Logs never shows the machine the shots
    # run on.
    journal: list = field(default_factory=list)
    # Sizes beyond `VIEWPORTS` its pictures are taken at (`EXTRA_VIEWPORTS`).
    sizes: list = field(default_factory=list)


def catalog() -> list[dict]:
    """The default collection's apps: name (directory), kind, id, directory and manifest."""
    out = subprocess_run(
        [sys.executable, str(REPO / "tools/apps/app_release.py"), "--collection", "default"],
    )
    return json.loads(out)["catalog"]


def subprocess_run(argv: list[str]) -> str:
    """Run `argv` and answer its standard output, failing with what it said."""
    import subprocess

    done = subprocess.run(argv, cwd=REPO, capture_output=True, text=True)
    if done.returncode != 0:
        raise Failed(f"{argv[0]} {argv[1:]}: {done.stderr.strip() or done.stdout.strip()}")
    return done.stdout


def has_window(entry: dict) -> bool:
    """Whether the app opens a window of its own: a tilolang package does, and
    a native app does unless its manifest declares a service (the launcher, the
    on-screen keyboard the shell draws, a compute worker), which has nothing to
    photograph."""
    if entry["kind"] == "tilolang":
        return True
    manifest = tomllib.loads((REPO / entry["manifest"]).read_text())
    return manifest.get("package", {}).get("kind", "app") == "app"


def load_plan(entry: dict) -> Plan:
    path = PLANS / f"{entry['name']}.toml"
    situations = []
    data = {}
    if path.is_file():
        data = tomllib.loads(path.read_text())
        unknown = set(data) - {"situation", "file", "repository", "journal", "sizes"}
        if unknown:
            raise ValueError(f"{path}: unknown keys {sorted(unknown)}")
        for raw in data.get("situation", []):
            name = raw.get("name", "")
            if not name or not name.replace("-", "").isalnum() or name != name.lower():
                raise ValueError(f"{path}: situation names are lowercase words joined by '-': {name!r}")
            steps = raw.get("steps", [])
            for step in steps:
                if len(step) != 1 or next(iter(step)) not in ALLOWED_STEPS:
                    raise ValueError(
                        f"{path}: situation {name}: a step is one of {sorted(ALLOWED_STEPS)}, got {step}"
                    )
            scenario = raw.get("scenario")
            if scenario is not None and (not isinstance(scenario, str) or not scenario):
                raise ValueError(f"{path}: situation {name}: a scenario is a name, got {scenario!r}")
            situations.append(Situation(name, raw.get("title", name), steps, scenario))
        if not situations:
            raise ValueError(f"{path}: no situations")
        names = [s.name for s in situations]
        if len(set(names)) != len(names):
            raise ValueError(f"{path}: situation names repeat")
    else:
        situations.append(Situation("opened", "The window as it opens"))
    sizes = data.get("sizes", []) if path.is_file() else []
    if not isinstance(sizes, list) or any(size not in EXTRA_VIEWPORTS for size in sizes):
        raise ValueError(f"{path}: sizes are a list of {sorted(EXTRA_VIEWPORTS)}, got {sizes!r}")
    files = data.get("file", []) if path.is_file() else []
    repositories = data.get("repository", []) if path.is_file() else []
    journal = data.get("journal", []) if path.is_file() else []
    for item in [*files, *repositories]:
        relative = Path(item.get("path", ""))
        if not item.get("path") or relative.is_absolute() or ".." in relative.parts:
            raise ValueError(f"{path}: a home item's path is relative to the home: {item!r}")
    for staged in journal:
        unknown = set(staged) - {"minutes_ago", "priority", "unit", "identifier", "message", "pid"}
        if unknown:
            raise ValueError(f"{path}: a journal entry has no {sorted(unknown)}")
        if not isinstance(staged.get("minutes_ago"), int) or staged["minutes_ago"] < 0:
            raise ValueError(f"{path}: a journal entry says how many minutes ago it was written: {staged!r}")
        if staged.get("priority") not in range(8):
            raise ValueError(f"{path}: a journal entry's priority is 0 (emergency) to 7 (debug): {staged!r}")
        if not isinstance(staged.get("message"), str) or not staged["message"]:
            raise ValueError(f"{path}: a journal entry has a message: {staged!r}")
        for name in ("unit", "identifier"):
            if name in staged and not isinstance(staged[name], str):
                raise ValueError(f"{path}: a journal entry's {name} is text: {staged!r}")
        if "pid" in staged and (not isinstance(staged["pid"], int) or staged["pid"] < 1):
            raise ValueError(f"{path}: a journal entry's pid is a process id: {staged!r}")
    for item in files:
        if "base64" not in item:
            continue
        try:
            base64.b64decode(item["base64"], validate=True)
        except (ValueError, TypeError) as error:
            raise ValueError(f"{path}: a seeded file's base64 does not decode: {error}") from error
    return Plan(
        entry["name"], entry.get("id", entry["name"]), entry["kind"], entry.get("dir"),
        situations, files, repositories, journal, sizes,
    )


def seed_home(plan: Plan, home: Path, env: dict) -> None:
    """Put the plan's files and repositories in the session's home."""
    for item in plan.files:
        target = home / item["path"]
        target.parent.mkdir(parents=True, exist_ok=True)
        if "base64" in item:
            target.write_bytes(base64.b64decode(item["base64"]))
        else:
            target.write_text(item.get("text", ""))
    import subprocess

    git_env = {**env, "GIT_AUTHOR_DATE": "2026-06-30T09:00:00", "GIT_COMMITTER_DATE": "2026-06-30T09:00:00"}

    def git(repo: Path, *argv: str) -> None:
        subprocess.run(["git", "-C", str(repo), *argv], env=git_env, check=True, capture_output=True)

    for item in plan.repositories:
        repo = home / item["path"]
        repo.mkdir(parents=True, exist_ok=True)
        git(repo, "init", "-q", "-b", item.get("default_branch", "main"))
        git(repo, "config", "user.name", item.get("author", "Lena Hoffmann"))
        git(repo, "config", "user.email", item.get("email", "lena@example.org"))
        for commit in item.get("commit", []):
            for name, text in commit.get("files", {}).items():
                target = repo / name
                target.parent.mkdir(parents=True, exist_ok=True)
                target.write_text(text)
            git(repo, "add", "-A")
            git(repo, "commit", "-q", "-m", commit["message"])
        for branch in item.get("branches", []):
            git(repo, "branch", branch)
        for name, text in item.get("changes", {}).items():
            target = repo / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(text)


def seed_journal(plan: Plan, state: Path) -> Path | None:
    """Put the plan's journal where the session reads it, in place of the machine's own: the
    `journalctl -o json` lines `TILO_JOURNAL_FIXTURE` names, oldest first."""
    if not plan.journal:
        return None
    now = int(time.time() * 1_000_000)
    lines = []
    for at, entry in enumerate(sorted(plan.journal, key=lambda entry: -entry["minutes_ago"])):
        written = now - entry["minutes_ago"] * 60_000_000
        record = {
            "__REALTIME_TIMESTAMP": str(written),
            "__CURSOR": f"s=fixture;i={at:06d}",
            "_SYSTEMD_UNIT": entry.get("unit", ""),
            "SYSLOG_IDENTIFIER": entry.get("identifier", entry.get("unit", "")),
            "PRIORITY": str(entry["priority"]),
            "MESSAGE": entry["message"],
            "_HOSTNAME": "studio",
            "_BOOT_ID": "fixture",
            "_TRANSPORT": "journal",
        }
        if "pid" in entry:
            record["_PID"] = str(entry["pid"])
        lines.append(json.dumps(record))
    path = state / "journal.jsonl"
    path.write_text("\n".join(lines) + "\n")
    return path


def substitute(value, bindings: dict):
    """`{{name.path}}` in `value` replaced from what earlier steps bound, as the plans write
    them: dotted keys into objects and lists, and `|last` for the id at the end of an address."""
    if isinstance(value, str):
        whole = re.fullmatch(r"\{\{(.+?)\}\}", value)
        if whole:
            return lookup(whole.group(1), bindings)
        out, rest = "", value
        while "{{" in rest:
            before, _, after = rest.partition("{{")
            inner, _, rest = after.partition("}}")
            found = lookup(inner, bindings)
            out += before + (found if isinstance(found, str) else json.dumps(found))
        return out + rest
    if isinstance(value, list):
        return [substitute(item, bindings) for item in value]
    if isinstance(value, dict):
        return {key: substitute(item, bindings) for key, item in value.items()}
    return value


def lookup(path: str, bindings: dict):
    """The value at `path` (`name.key.0`), or with `|last` the part after its last `/`."""
    path, _, last = path.strip().partition("|")
    last = last == "last"
    segments = path.split(".")
    at = bindings.get(segments[0])
    if at is None and segments[0] not in bindings:
        raise Failed(f"no step bound {segments[0]!r} before {{{{{path}}}}}")
    for segment in segments[1:]:
        if isinstance(at, dict):
            at = at.get(segment)
        elif isinstance(at, list) and segment.isdigit() and int(segment) < len(at):
            at = at[int(segment)]
        else:
            raise Failed(f"{{{{{path}}}}}: {segments[0]} has no {segment!r} there")
    if last:
        if not isinstance(at, str):
            raise Failed(f"{{{{{path}|last}}}}: the value is not text")
        at = at.rsplit("/", 1)[-1]
    return at


def viewports(plan: Plan) -> list[tuple[str, tuple[int, int]]]:
    """Every size the plan's pictures are taken at, its own named ones included."""
    return [
        (size, viewport)
        for size, viewport in {**VIEWPORTS, **{size: EXTRA_VIEWPORTS[size] for size in plan.sizes}}.items()
    ]


def tapp_name(directory: str) -> str:
    """The file `tilolang build` names the package `apps/tl/<directory>`'s app after."""
    declared = re.search(r"^app\s+(\S+)", (REPO / directory / "app.tl").read_text(), re.M)
    return declared.group(1).rsplit(".", 1)[-1] if declared else directory


def tilolang_tool() -> Path:
    """The `tilolang` build makes beside the session (`bin/tilolang`)."""
    tool = real_apps.BUILD / "bin/tilolang"
    if not tool.is_file():
        raise Failed(f"no tilolang tool at {tool} (dist/dev/nested-session-build.sh)")
    return tool


def build_tapp(plan: Plan, state: Path, out: Path) -> Path:
    """`tilolang build` the plan's package against the runtime installed in the state: its signed
    package, which the session installs as the app."""
    runtime = (state / "apps/runtimes/.version").read_text().strip()
    directory = plan.directory or f"apps/tl/{plan.app.removeprefix('tl-')}"
    print(f"==> tilolang build {plan.app}", file=sys.stderr)
    subprocess_run([
        str(tilolang_tool()), "build", "--locked", str(REPO / directory),
        "--search", str(REPO / "apps/tl"), "--out", str(out),
        "--tilo-runtime", f"tilo-runtime/{runtime}",
        "--identity", str(real_apps.publisher_identity(state)),
    ])
    tapp = out / f"{tapp_name(directory)}.tapp"
    if not tapp.is_file():
        raise Failed(f"tilolang build made no {tapp}")
    return tapp


def session_env(plan: Plan, scenario: str | None, viewport: tuple[int, int],
                journal: Path | None) -> dict:
    """What the session is told of a plan's situation: the size its desktop starts at, the app and
    scenario it fills, the journal it stages, and the language its pictures are read in. The
    desktop starts `DESKTOP_MARGINS` larger than the picture, so a maximised window is exactly
    the plan's viewport."""
    width, height = viewport
    env = {
        "TILO_HEADLESS_SIZE": f"{width + DESKTOP_MARGINS[0]}x{height + DESKTOP_MARGINS[1]}",
        "LANG": "en_US.UTF-8",
        "LC_ALL": "C.UTF-8",
    }
    if scenario is not None:
        env["TILO_SEED_APPS"] = plan.app_id
        env["TILO_SEED_SCENARIO"] = scenario
    if journal is not None:
        env["TILO_JOURNAL_FIXTURE"] = str(journal)
    return env


def window_of(session: Session, app: str) -> dict | None:
    """The app's window as the shell drew it, once it is mapped."""
    for window in session.windows(app):
        if window.get("app_id") == app and window.get("rect"):
            return window
    return None


def until_window(session: Session, app: str, deadline: float = 120.0) -> dict:
    """The app's window, waiting for the shell to draw it."""
    began = time.monotonic()
    while True:
        window = window_of(session, app)
        if window is not None:
            return window
        if time.monotonic() - began >= deadline:
            raise Failed(f"the window of {app} was not drawn")
        time.sleep(0.1)


def fit_window(session: Session, plan: Plan, viewport: tuple[int, int]) -> dict:
    """The app's window given the plan's viewport, as the session lays it out: its group takes
    the whole strip, and the desktop started `DESKTOP_MARGINS` larger, so the window is the
    viewport."""
    window = until_window(session, plan.app_id)
    group = window.get("group")
    if group is not None and tuple(window["rect"][2:]) != viewport:
        # The window's own control, not a maximised window: maximising recreates the window's
        # surface, and the controls the app describes to it go with the one before. The bar's
        # "This window" menu carries the share of the strip the window takes, "Wide" being all
        # of it, which the shell's view runs as the session's own `resize`.
        try:
            session.click_named("This window")
            offered = time.monotonic()
            while True:
                try:
                    session.click_named("Wide")
                    break
                except Failed:
                    if time.monotonic() - offered >= 5:
                        raise
                    time.sleep(0.05)
        except Failed:
            pass
        began = time.monotonic()
        while time.monotonic() - began < 10:
            current = window_of(session, plan.app_id)
            if current is not None and tuple(current["rect"][2:]) == viewport:
                return current
            time.sleep(0.1)
    return window_of(session, plan.app_id) or window


def until_actions(session: Session, app: str, deadline: float = 120.0) -> list[dict]:
    """The actions the app offers, waiting for it to publish them."""
    began = time.monotonic()
    while True:
        rows = session.actions(app=app)
        if rows:
            return rows
        if time.monotonic() - began >= deadline:
            raise Failed(f"{app} offered no actions")
        time.sleep(0.1)


def inside_address(name: str) -> str:
    """`name` without the app a published address carries (`tl:<app>:<id>` is `<id>`)."""
    if name.startswith("tl:"):
        app, _, resource = name[3:].partition(":")
        if app and resource:
            return resource
    return name


def names_one_resource(one: str, other: str) -> bool:
    """Whether `one` and `other` name the same resource: the same address, the same id inside it,
    or a list row's key over the id it presents."""
    if one == other:
        return True
    carried, named = inside_address(one), inside_address(other)
    if carried == named:
        return True
    key = carried.removeprefix("key:")
    if key == named:
        return True
    row = key.split("~", 1)[1] if "~" in key else key
    if row == named:
        return True
    return row.split("/", 1)[1] == named if "/" in row else row == named


def action_row(rows: list[dict], resource: str, action: str) -> dict | None:
    """The catalogue row offering `resource`'s `action`: a run may name the app's records by the
    ids its package fixed, so the address is the one the plan writes."""
    for row in rows:
        at = address(row)
        if at is not None and at[1] == action and names_one_resource(at[0], resource):
            return row
    return None


def bound(answer: dict | str) -> dict:
    """What a step binds for the ones after it: the action's value, and the resource addresses it
    made or revealed (`{{name.resources.0}}`)."""
    output = answer.get("Completed") if isinstance(answer, dict) else None
    output = (output or {}).get("output") if isinstance(output, dict) else None
    output = output if isinstance(output, dict) else {}
    return {"value": output.get("value"), "resources": output.get("resources") or []}


def refusal(answer: dict | str) -> str | None:
    """Why an invocation's answer says it failed, or None when it did not."""
    failed = answer.get("Failed") if isinstance(answer, dict) else None
    if failed is None:
        return None
    error = (failed or {}).get("error") if isinstance(failed, dict) else None
    return json.dumps(error if error is not None else failed)


def published_resource(session: Session, plan: Plan, address: str) -> dict | None:
    """The catalogue's row for the resource `address` names, once the app publishes it."""
    began = time.monotonic()
    while True:
        for row in session.actions(app=plan.app_id):
            resource = row.get("resource") or {}
            if names_one_resource(resource.get("id") or "", address):
                return row
        if time.monotonic() - began >= 30:
            return None
        time.sleep(0.1)


def reference_arguments(session: Session, plan: Plan, args: dict) -> dict:
    """`args` with each published resource a plan names (`{"resource": "<address>"}`) answered as
    the reference its action takes: the app, kind, id and label the catalogue lists it by."""
    resolved = {}
    for name, value in args.items():
        if (
            isinstance(value, dict)
            and set(value) == {"resource"}
            and isinstance(value["resource"], str)
        ):
            address = value["resource"]
            row = published_resource(session, plan, address)
            if row is None:
                raise Failed(
                    f"argument {name!r} names {address!r}, which this app publishes nothing of")
            resource = row.get("resource") or {}
            resolved[name] = {
                "app": row.get("app_id") or plan.app_id,
                "kind": resource.get("kind") or "",
                "id": address,
                "label": resource.get("label") or "",
            }
        else:
            resolved[name] = value
    return resolved


def invoke(session: Session, plan: Plan, step: dict, bindings: dict) -> dict:
    """Run one `invoke` step through the session's dispatch, as the person: what the action
    answered, bound for the steps after it."""
    resource = substitute(step["resource"], bindings)
    action = step["action"]
    args = substitute(step.get("args"), bindings) if step.get("args") is not None else None
    if not isinstance(resource, str):
        raise Failed(f"invoke names a resource as text, got {resource!r}")
    if isinstance(args, dict):
        args = reference_arguments(session, plan, args)
    rows = until_actions(session, plan.app_id)
    began = time.monotonic()
    row = action_row(rows, resource, action)
    while row is None:
        if time.monotonic() - began >= 30:
            offered = sorted({address(row)[0] for row in rows if address(row)})
            raise Failed(f"{plan.app_id} offers no {action} of {resource}; it offers {offered}")
        time.sleep(0.1)
        rows = session.actions(app=plan.app_id)
        row = action_row(rows, resource, action)
    answer = session.invoke_row(row, args)
    refused = refusal(answer)
    if refused is not None:
        raise Failed(f"{plan.app_id}'s {action} of {resource} was refused: {refused}")
    if step.get("bind"):
        bindings[step["bind"]] = bound(answer)
    return answer if isinstance(answer, dict) else {"answer": answer}


def press(session: Session, step) -> None:
    """Press one control, by the words a person reads it by or by what it does: the control the
    window offers once the step before it has settled."""
    if isinstance(step, str):
        step = {"name": step}
    name = step.get("name")
    identity = step.get("identity")
    verb = step.get("verb", "activate")
    if not name and not identity:
        raise Failed(f"a press names a control's words or what it does: {step!r}")
    offered = lambda: bool(session.targets(
        names=[name] if name else [],
        identities=[identity] if identity else [],
    ))
    until(offered, f"the control {name or identity!r}", 30, 0.05)
    if name:
        session.click_named(name, verb)
    else:
        session.click_doing(identity, verb)


def wait_for_named(session: Session, step: dict) -> None:
    """Wait until the window offers the control `target` names."""
    timeout = step.get("timeout_ms", 30000) / 1000.0
    began = time.monotonic()
    while True:
        if any(target.get("name") == step["target"] for target in session.targets(names=[step["target"]])):
            return
        if time.monotonic() - began >= timeout:
            raise Failed(f"no control named {step['target']!r} was offered")
        time.sleep(0.1)


def search(session: Session, plan: Plan, query: str) -> None:
    """Open the system's search scoped to the app, with `query` typed in it, and wait for its
    rows."""
    session.invoke(SHELL, SHELL_RESOURCE, "search", {"query": query, "app": plan.app_id})
    began = time.monotonic()
    while True:
        answer = session.search_rows()
        if answer.get("query") == query and not answer.get("searching"):
            return
        if time.monotonic() - began >= 45:
            raise Failed(f"the search for {query!r} never showed its rows")
        time.sleep(0.1)


def with_home(value, home: Path):
    """`${HOME}` in a step replaced by the session's home: the profile the plan seeded."""
    if isinstance(value, str):
        return value.replace("${HOME}", str(home))
    if isinstance(value, list):
        return [with_home(item, home) for item in value]
    if isinstance(value, dict):
        return {key: with_home(item, home) for key, item in value.items()}
    return value


def drive(session: Session, plan: Plan, situation: Situation) -> None:
    """Reach the situation: its steps, in order, through the session's dispatch and the controls
    the window offers."""
    bindings: dict = {}
    today = datetime.date.today()
    home = session.state / "home"
    for raw in situation.steps:
        name, step = next(iter(raw.items()))
        step = with_home(resolve_dates(step, today), home)
        if name == "invoke":
            invoke(session, plan, step, bindings)
        elif name == "press":
            press(session, substitute(step, bindings))
        elif name == "search":
            search(session, plan, step)
        elif name == "wait_for_named":
            wait_for_named(session, step)


def set_theme(session: Session, dark: bool) -> None:
    """Switch the appearance the app draws through the person's settings, and wait for it."""
    session.invoke(SETTINGS, APPEARANCE, "set-dark-mode", {"on": dark})
    began = time.monotonic()
    while True:
        found = session.control({"op": "settings"})
        drawn = found.get("draws_dark")
        if drawn is None or drawn == dark:
            return
        if time.monotonic() - began >= 20:
            raise Failed(f"the session never drew the {'dark' if dark else 'light'} theme")
        time.sleep(0.05)


def capture(session: Session, plan: Plan, situation: Situation, size: str, app_dir: Path,
            viewport: tuple[int, int]) -> list[dict]:
    """The situation's pictures: each theme, the app's window as the session drew it. The session
    writes each frame where it may (its own state), and the picture is kept with the plan's."""
    window = fit_window(session, plan, viewport)
    rect = window["rect"]
    shots_dir = session.state / "shots"
    shots_dir.mkdir(parents=True, exist_ok=True)
    shots = []
    for theme in THEMES:
        before = session.presented_frames()
        set_theme(session, theme == "dark")
        # The switch is drawn on the next frame the session presents.
        until(lambda: session.presented_frames() > before, "the theme to be drawn", 20, 0.02)
        taken = shots_dir / f"{situation.name}-{theme}-{size}.png"
        taken.unlink(missing_ok=True)
        session.control({"op": "snapshot", "path": str(taken), "rect": rect})
        until(lambda: taken.is_file() and taken.stat().st_size > 0, f"the picture {taken.name}", 30)
        path = app_dir / taken.name
        shutil.copyfile(taken, path)
        shots.append({"path": str(path), "theme": theme, "viewport": window_rect_size(rect)})
    return shots


def window_rect_size(rect: list) -> tuple[int, int]:
    return (int(rect[2]), int(rect[3]))


def until(check, what: str, deadline: float, step: float = 0.1):
    """`check` until it answers something truthy, or fail naming `what`."""
    began = time.monotonic()
    while True:
        found = check()
        if found:
            return found
        if time.monotonic() - began >= deadline:
            raise Failed(f"waited for {what}")
        time.sleep(step)


def launch(session: Session, plan: Plan) -> None:
    """Open the app, and answer the question it asks before its process starts: an installed app
    whose manifest declares the network is held until the person answers what it may reach, and
    the answer is a control the shell offers ("Allow"). The app's window comes after it. The
    session's device takes its workspace in as it starts, and its first listing answers only
    once that workspace is here, so the open waits for it."""
    began = time.monotonic()
    while True:
        try:
            session.open(plan.app_id)
            break
        except Failed as error:
            if "hasn't joined it" not in str(error) or time.monotonic() - began >= 120:
                raise
            time.sleep(0.25)
    began = time.monotonic()
    answered = False
    while time.monotonic() - began < 120:
        allow = next(iter(session.targets(prefixes=["Allow"])), None)
        if allow is not None and (allow.get("name") or "").startswith("Allow"):
            try:
                session.click_named(allow["name"])
            except Failed:
                # The question may have been taken down between the listing and the press; the
                # check below says whether it is answered.
                pass
            answered = True
            break
        # An app that asks nothing starts as it opens.
        if window_of(session, plan.app_id) is not None:
            return
        time.sleep(0.05)
    if answered:
        # The person's yes is the question taken down: one still offered is no answer.
        until(lambda: not any(
            (target.get("name") or "").startswith("Allow")
            for target in session.targets(prefixes=["Allow"])),
            "the question to be answered", 10, 0.05)


def run_situation(session: Session, plan: Plan, situation: Situation, size: str,
                  app_dir: Path, viewport: tuple[int, int]) -> dict:
    """Open the app in `session`, reach the situation and take its pictures."""
    began = time.monotonic()
    status, log = 0, ""
    shots: list[dict] = []
    try:
        launch(session, plan)
        # The window's process drew before its instance answers actions: a step that arrived
        # earlier would reach a store that does not know the app's records yet. The wait is the
        # walks' own (their launch waits this long for the app's first frame).
        session.answering(plan.app_id, deadline=120)
        fit_window(session, plan, viewport)
        drive(session, plan, situation)
        shots = capture(session, plan, situation, size, app_dir, viewport)
    except (Failed, OSError) as error:
        status, log = "failed", str(error)
        shots = []
    seconds = round(time.monotonic() - began, 1)
    return situation_outcome(app_dir, plan, situation, shots, status, log, seconds, size)


def situation_outcome(
    app_dir: Path, plan: Plan, situation: Situation, shots: list, status, log: str, seconds: float,
    size: str,
) -> dict:
    missing = [shot["path"] for shot in shots if not Path(shot["path"]).is_file()]
    ok = status == 0 and not missing and bool(shots)
    if not ok:
        (app_dir / f"{situation.name}-{size}.log").write_text(
            f"{plan.app}/{situation.name}: {log or 'no picture was taken'}\n")
    return {
        "app": plan.app,
        "situation": situation.name,
        "title": situation.title,
        "ok": ok,
        "status": status,
        "seconds": seconds,
        "missing": [Path(path).name for path in missing],
        "shots": [
            {"file": Path(s["path"]).name, "theme": s["theme"], "viewport": s["viewport"]}
            for s in shots if Path(s["path"]).is_file()
        ],
        "log_tail": "" if ok else log[-2000:],
    }


def prepare_states(states: dict[str, Path], plans: list[Plan], work: Path) -> dict[str, Path]:
    """Prepare a session state for every viewport, and install every app and its package in each:
    the runtime is baked once and the packages are built once, and every state shares the work
    that does not belong to one session's home, identity and workspace."""
    native = " ".join(plan.app for plan in plans if plan.kind != "tilolang")
    for size, state in states.items():
        print(f"==> preparing the {size} state", file=sys.stderr)
        state.mkdir(parents=True, exist_ok=True)
        real_apps.prepare(state, apps=native)
        # Where the session writes the frames it takes: the session account's, as its state is.
        (state / "shots").mkdir(parents=True, exist_ok=True)
        for plan in plans:
            seed_home(plan, state / "home", os.environ)
    base = next(iter(states.values()))
    tapps = []
    for plan in plans:
        if plan.kind != "tilolang":
            continue
        built = work / "build" / plan.app
        built.mkdir(parents=True, exist_ok=True)
        tapps.append(build_tapp(plan, base, built))
    for state in states.values():
        install_tapps(state, tapps, real_apps.app_publisher(base))
    return {
        size: (state, {plan.app: seed_journal(plan, state) for plan in plans})
        for size, state in states.items()
    }

def install_tapps(state: Path, tapps: list[Path], publisher: str) -> None:
    """Install the signed packages, signed by `publisher`, into `state`'s own store, once, so
    every session of it opens them without installing anything: the session script's own
    install path."""
    argv = [str(real_apps.SESSION), "--no-build", "--prepare-only", "--headless",
            "--apps", "", "--state", str(state), "--app-publisher", publisher]
    for tapp in tapps:
        argv += ["--install-tapp", str(tapp)]
    real_apps.run(argv, cwd=REPO)


def run_plan(plan: Plan, state: Path, journals: dict, out: Path, logs: Path, size: str,
             viewport: tuple[int, int], publishers: list[str]) -> list[dict]:
    """Every situation of `plan` at `size`, one session each: a session of its own means no
    picture shows another situation's data, and a scenario fills the session the situation
    names."""
    app_dir = out / plan.app
    app_dir.mkdir(parents=True, exist_ok=True)
    outcomes = []
    for situation in plan.situations:
        session = Session(state)
        env = session_env(plan, situation.scenario, viewport, journals[plan.app])
        try:
            session.start(apps="", fresh=True, out=logs / plan.app,
                          tag=f"{plan.app}-{situation.name}-{size}", env=env,
                          app_publishers=publishers)
            outcome = run_situation(session, plan, situation, size, app_dir, viewport)
            try:
                written(app_dir, session, plan)
            except (Failed, OSError):
                pass
        except (Failed, OSError) as error:
            said = str(error)
            for extra in (session.launcher_log, session.state / "logs" / "session.log"):
                if extra is not None and extra.is_file():
                    kept = app_dir / f"{situation.name}-{size}-{extra.stem}.log"
                    shutil.copyfile(extra, kept)
                    said += "\n" + "\n".join(kept.read_text(errors="replace").strip().splitlines()[-40:])
            outcome = situation_outcome(app_dir, plan, situation, [], "failed", said, 0.0, size)
        finally:
            session.stop()
        print(f"{'ok  ' if outcome['ok'] else 'FAIL'} {plan.app}/{situation.name} ({size}) "
              f"({outcome['seconds']}s)", flush=True)
        outcomes.append(outcome)
    return outcomes


_WRITTEN: set[str] = set()
_WRITTEN_LOCK = threading.Lock()


def written(app_dir: Path, session: Session, plan: Plan) -> None:
    """What a plan's directory keeps beside the pictures, once: the actions the app offers, and
    the window the first situation laid out with what each control says to assistive
    technology."""
    with _WRITTEN_LOCK:
        if plan.app in _WRITTEN:
            return
        _WRITTEN.add(plan.app)
    (app_dir / "resources.json").write_text(
        json.dumps({"resources": session.actions(app=plan.app_id)}, indent=2) + "\n")
    (app_dir / "inspect.json").write_text(
        json.dumps({"windows": session.windows(plan.app_id), "targets": session.targets()},
                   indent=2) + "\n")


def write_reports(out: Path, plan: Plan, app_dir: Path, outcomes: list[dict]) -> None:
    """What a plan's directory keeps beside the pictures: its situations and their pictures."""
    manifest = {
        "app": plan.app,
        "id": plan.app_id,
        "situations": [
            {
                "name": situation.name,
                "title": situation.title,
                "shots": [
                    {"file": shot["file"], "theme": shot["theme"],
                     "viewport": shot["viewport"]}
                    for outcome in outcomes
                    if outcome["situation"] == situation.name
                    for shot in outcome["shots"]
                ],
            }
            for situation in plan.situations
        ],
    }
    (app_dir / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")


def run_size(size: str, viewport: tuple[int, int], plans: list[Plan], state: Path,
             journals: dict, out: Path, logs: Path,
             publishers: list[str]) -> list[dict]:
    """Every plan's situations at `size`, one session at a time on the state prepared for it."""
    outcomes = []
    for plan in plans:
        if size not in [name for name, _ in viewports(plan)]:
            continue
        outcomes.extend(run_plan(plan, state, journals, out, logs, size, viewport, publishers))
    return outcomes


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--apps", default="", help="space-separated app directory names (default: all)")
    parser.add_argument("--jobs", type=int, default=max(1, (os.cpu_count() or 2) // 2))
    args = parser.parse_args()
    args.out = args.out.resolve()
    # Each viewport's sessions get a private runtime directory derived from their state, so two
    # run beside each other without meeting; a seat's own login directory is one session's.
    os.environ.pop("TILO_SESSION_RUNTIME", None)

    entries = catalog()
    # A plan is found by the app's own name in the collection. One left under a name no app has
    # would be skipped without a word, and the app captured as it opens: fewer situations than
    # its plan asks for, and nothing said about it. So a plan whose name no app answers to
    # stops the run.
    named = {entry["name"] for entry in entries}
    orphans = sorted(path.stem for path in PLANS.glob("*.toml") if path.stem not in named)
    if orphans:
        parser.error(
            f"no app of the default collection is named {', '.join(orphans)}: "
            f"rename each plan in {PLANS} to the app it captures"
        )
    if args.apps.split():
        wanted = set(args.apps.split())
        unknown = wanted - {e["name"] for e in entries}
        if unknown:
            parser.error(f"not in the default collection: {' '.join(sorted(unknown))}")
        entries = [e for e in entries if e["name"] in wanted]
    services = sorted(entry["name"] for entry in entries if not has_window(entry))
    entries = [entry for entry in entries if has_window(entry)]
    plans = [load_plan(entry) for entry in entries]
    for plan in plans:
        shutil.rmtree(args.out / plan.app, ignore_errors=True)
    args.out.mkdir(parents=True, exist_ok=True)
    # Sessions, packages and logs live outside the pictures' directory: the check keeps what is
    # under `--out`, and a runtime bundle is not evidence.
    work = Path(tempfile.mkdtemp(prefix="tilo-screenshots-", dir="/var/tmp"))
    work.chmod(0o755)
    try:
        return photograph(args, entries, plans, services, work)
    finally:
        shutil.rmtree(work, ignore_errors=True)


def photograph(args, entries, plans, services, work: Path) -> int:
    """Prepare the sessions and take every plan's pictures, writing them under `--out`."""
    # Each viewport is a session of its own: the session's display is the size the picture is
    # taken at, so a window is laid out as a person at that size sees it.
    sizes: dict[str, tuple[int, int]] = {}
    for plan in plans:
        sizes.update(viewports(plan))
    states = {size: work / "state" / size for size in sizes}

    started = time.monotonic()
    try:
        prepared = prepare_states(states, plans, work)
    except Failed as error:
        print(f"FAIL: {error}", flush=True)
        return 1
    logs = args.out / "logs"
    # Every state's packages are the first state's, signed by its key (prepare_states). A session
    # start writes its state's list of system app publishers afresh, so a state other than the
    # first is told that key each time: without it its device daemon refuses to record Settings as
    # the default app, founds no person, and the session ends before it opens anything.
    base = next(iter(states.values()))
    publishers = [real_apps.app_publisher(base)]
    outcomes: list[dict] = []
    with concurrent.futures.ThreadPoolExecutor(max_workers=min(args.jobs, len(states))) as pool:
        futures = [
            pool.submit(run_size, size, viewport, plans, prepared[size][0],
                        prepared[size][1], args.out, logs, publishers)
            for size, viewport in sizes.items()
        ]
        for future in concurrent.futures.as_completed(futures):
            outcomes.extend(future.result())
    for plan in plans:
        write_reports(args.out, plan, args.out / plan.app,
                      [outcome for outcome in outcomes if outcome["app"] == plan.app])
    summary = {
        "apps": len(plans),
        "services_without_a_window": services,
        "situations": len(outcomes),
        "shots": sum(len(outcome["shots"]) for outcome in outcomes),
        "seconds": round(time.monotonic() - started, 1),
        "failures": sorted(
            (outcome for outcome in outcomes if not outcome["ok"]),
            key=lambda outcome: (outcome["app"], outcome["situation"]),
        ),
    }
    (args.out / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    for outcome in summary["failures"]:
        print(f"FAIL {outcome['app']}/{outcome['situation']}: {outcome['title']}", flush=True)
        for line in outcome["log_tail"].splitlines():
            print(f"  | {line}", flush=True)
    print(
        f"{summary['shots']} screenshots of {summary['apps']} apps in {summary['seconds']}s; "
        f"{len(summary['failures'])} situation(s) failed (see {args.out / 'summary.json'})"
    )
    return 1 if summary["failures"] else 0


if __name__ == "__main__":
    sys.exit(main())
