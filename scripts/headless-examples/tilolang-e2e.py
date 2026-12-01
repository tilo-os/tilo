#!/usr/bin/env python3
"""tilolang apps end to end, as real and independent Tilo apps.

Builds the notes, chat, tasks and today packages with `tilolang build`, installs
them into a headless nested Tilo session (dist/dev/nested-session.sh) that
renders on lavapipe and never opens this machine's GPU (`--software`), and
checks through the semantic control surface (tilo-control) what an installed
app gets on a real system:

  registry   each package is an application under its own id, name and category
  launch     each runs its own process from the tilolang runtime bundle, in its
             own sandbox (user, mount and pid namespaces of its own), and the
             compositor admits its window under its own app id: a sandboxed
             client reaches the compositor only through verified launch ownership
  gpu        the shell, its render service and every app load no Vulkan driver
             but lavapipe
  actions    each app publishes its actions; a "New ..." action changes the
             app's record (its history gains the change)
  history    the workspace's History lists that change of Tasks' record, a record the
             workspace's store keeps under an id of its own
  hosts      each app's window holds none of its data (a spare window process bound to it): its
             instance runs in a tilolang host, and the apps of one publisher in one
             workspace share one host process, handed every window's instance
  hosted-here the session's own workspace is one this device holds, so no app waits
             on a host: each shows its own state as first opened (first-*.png)
  snapshot   a PNG of the nested session per app, in OUT
  windows    a second window of Tasks, opened as a person opens one from search (its row
             with Ctrl+Enter), is a second window of the same process and its instance runs
             in the same host; a task typed into either window shows in the other at once, and
             each window names the controls of its own content where it stands
  titles     each tab is named by the page its window shows, not by its app: the two windows of
             Tasks read Today, the place both stand on, not Tasks, the app's name, so a person
             reads which page a window is at without opening it (titles-window-*.png)
  today      Today's Tasks card reads Tasks' own record: the tasks typed into Tasks' Today
             show in Today's window, which holds none of them itself (today-*.png); one is
             marked done by its box, a checkbox Tasks' window names ("Mark ... done"), another
             from its row's menu, pressed by name as a tool presses it, and Today's "Morning
             cleanup", found by the action it runs and pressed where its header stands it, runs
             on them and asks the person before changing Tasks and Notes
  places     a window grouped beside another, too narrow for Tasks' sidebar, still reaches its
             places through its own toggle, pressed by name as a tool presses a control, though
             another window goes by that name too: Inbox chosen there takes that window to the
             Inbox, the other staying where it was (places-*.png)
  reopened   a task Tasks holds before the session stops shows in Today's card after it starts
             again and Today opens: Today reads what Tasks' record already held, not only what
             arrives while it is open (today-reopened.png)
  record-open a task no window shows opens from search: Enter on its row takes a window of
             Tasks to its place and its page, its tab named by it; Ctrl+Enter opens a window
             of its own beside, named by the task (record-open*.png)
  activation "Show this window" answers for tilolang Notes
  read       the API's `read` of tilolang Notes lists the workspace's records, and
             the notebook's read lists its notes by the ids a read takes
  idle       each app untouched for 10 s, the tilolang host that runs the apps'
             instances included: every thread of them sleeps
  routes     the broker's route access, as the attested launch of an app: the
             collaboration probe (tools/collab-probe) is installed as Today
             (which declares that it reads Notes' kinds) and as Chat (which
             declares no read), in a second start of the same throwaway session.
             Chat cannot join Notes' route at all; Today joins it to read, and
             its write is refused.

Usage:
  scripts/headless-examples/tilolang-e2e.py [--no-build] [--out DIR] [--keep]

Without --no-build it builds the nested session (dist/dev/nested-session-build.sh,
which builds the tilolang tool too) and the probe with cargo. Each run
uses a fresh throwaway session state in OUT/state and removes its compositor,
runtime directory and processes at the end; --keep leaves the session running
(stop it with `kill $(cat OUT/state/session.pid)`). The verdict is OUT/summary.json; the
exit status is non-zero when a check fails. Never touches the live desktop.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import time
import zlib
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(Path(__file__).resolve().parent))
# The session this checks and the tools that act in it: one harness for every
# check of a desktop with the tree's apps (scripts/headless-examples/real_apps.py).
from real_apps import (BUILD, TARGET, Failed, Session, address, prepare, record, run,  # noqa: E402
                      until)


def app_id(name: str) -> str:
    """The application id of the tilolang package `name` (its directory under apps/tl), as its
    `app.tl` declares it: a package that took another id than `so.tilo.lang.<name>` (Chat and
    Tasks did) is found by the name this check knows it by."""
    declared = re.search(r"^app\s+(\S+)",
                         (REPO / "apps" / "tl" / name / "app.tl").read_text(), re.M)
    if declared is None:
        raise Failed(f"apps/tl/{name}/app.tl declares no app")
    return declared.group(1)


BIN = BUILD / "bin"
SHELL_RESOURCE = "desktop:shell"
APPS = ["notes", "chat", "tasks", "today"]
# What the check reads from the session's log: which window process the session bound to an app is
# information the session logs at info, and only RUST_LOG asks for it. The device's daemon takes
# RUST_LOG as it is, without the targets the session keeps whatever it says: the hand-over of each
# window's instance to its host (`tilo::launch_latency`) and what a host its apps run in says
# (`tilo::app_output`, the probe's routes among it) are asked for here.
SESSION_LOG = ("warn,tilo::launch_latency=info,tilo::app_output=info,"
               "tilo_session::apps::spares=info,tilo::publications=debug,"
               "tilo::collaboration::shovel=debug")
PROBE_RUNTIME = "0.1.0+probe"
# The routes the probe tries as each app: Today declares that it reads Notes'
# kinds; Chat declares no read of them.
PROBE_ROUTES = {
    "today": ["so.tilo.notes", "so.tilo.lang.today"],
    "chat": ["so.tilo.notes"],
}


# --- words ----------------------------------------------------------------------
#
# Every control and action is found by what the session names it in its own language: the words
# a catalogue gives its key there, never English written into this check. A German session (LANG
# =de_DE.UTF-8) presses "Morgenroutine" where an English one presses "Morning cleanup".

def session_language() -> str:
    """The language the session speaks, as the locale this check runs in names it (`de-DE`)."""
    for name in ("LC_ALL", "LC_MESSAGES", "LANGUAGE", "LANG"):
        value = os.environ.get(name, "").split(":")[0].split(".")[0]
        if value and value not in ("C", "POSIX"):
            return value.replace("_", "-")
    return "en-US"


LANGUAGE = session_language()


def fluent(path: Path) -> dict[str, str]:
    """The messages and attributes of the Fluent catalogue at `path`, as [`fluent_text`] reads
    them; none for a file the unit does not ship."""
    return fluent_text(path.read_text()) if path.is_file() else {}


def fluent_text(text: str) -> dict[str, str]:
    """The messages and attributes of a Fluent catalogue in `text` (`key`, `key.attr`), each its
    pattern on one line, the default variant of a selector access for the selector."""
    found: dict[str, str] = {}
    key = base = None
    for line in text.splitlines():
        entry = re.fullmatch(r"([A-Za-z][\w-]*) =\s?(.*)", line)
        attribute = re.fullmatch(r"\s+\.([\w-]+) =\s?(.*)", line)
        default = re.fullmatch(r"\s+\*\[[^\]]*\]\s?(.*)", line)
        if entry:
            base = key = entry.group(1)
            found[key] = entry.group(2)
        elif attribute and base:
            key = f"{base}.{attribute.group(1)}"
            found[key] = attribute.group(2)
        elif default and key:
            found[key] = re.sub(r"\{\s*\$[\w-]+\s*->\s*$", "", found[key]) + default.group(1)
    return found


def source_catalogue(unit: str) -> dict[str, str]:
    """The words a unit's build writes in its source language: the catalogue a crate commits, or
    the one a tilolang package's compiler writes from its sources."""
    directory = REPO / unit
    if (directory / "app.tl").is_file():
        builder = BIN / "tilolang"
        if not builder.is_file():
            raise Failed(f"no tilolang at {builder} to read {unit}'s words")
        result = subprocess.run([str(builder), "catalogue", str(directory)],
                                capture_output=True, text=True, check=False)
        if result.returncode != 0:
            raise Failed(f"{unit}: {result.stderr.strip()}")
        return fluent_text(result.stdout)
    return fluent(directory / "locales" / "en-US.ftl")


def say(unit: str, key: str, language: str | None = None, **args) -> str:
    """The words `key` reads in `language` (the session's) in the catalogues of `unit`, the
    directory holding its `locales/`: its translation, else its source, with `args` placed."""
    locales = REPO / unit / "locales"
    language = language or LANGUAGE
    shipped = [language, *sorted(p.stem for p in locales.glob(f"{language.split('-')[0]}-*.ftl"))]
    words = next((fluent(locales / f"{each}.ftl")[key] for each in shipped
                  if key in fluent(locales / f"{each}.ftl")), None)
    words = words if words is not None else source_catalogue(unit).get(key)
    if words is None:
        raise Failed(f"{unit}'s catalogues hold no {key!r}")
    for name, value in args.items():
        words = re.sub(r"\{\s*\$" + name + r"\s*\}", str(value), words)
    return words


def window_language(name: str) -> str:
    """The language a window of the tilolang app `name` reads in: the session's when the app
    ships it, its source language otherwise (`tilo_history::window_language`)."""
    locales = REPO / "apps/tl" / name / "locales"
    if (locales / f"{LANGUAGE}.ftl").is_file():
        return LANGUAGE
    same = sorted(locales.glob(f"{LANGUAGE.split('-')[0]}-*.ftl"))
    return same[0].stem if same else "en-US"


def app_id_of(name: str, declared: str) -> str:
    """The stable id the tilolang app `name` keeps its declaration `declared` under (`app.ids`)."""
    for line in (REPO / "apps/tl" / name / "app.ids").read_text().splitlines():
        left, _, right = line.partition(" = ")
        if left.strip() == declared:
            return right.strip()
    raise Failed(f"apps/tl/{name} declares no {declared!r}")


def tasks_place(key: str) -> str:
    """What Tasks' window calls its place `key` (`today`, `inbox`): the filter's own words."""
    return say("apps/tl/tasks", f"d-{app_id_of('tasks', 'Task')}-filter-{key}",
               window_language("tasks"))


def toolkit_word(name: str, key: str) -> str:
    """The toolkit's word `key` as a window of the tilolang app `name` reads it."""
    return say("crates/ui/ui-base", key, window_language(name))


def app_name(name: str) -> str:
    """What a person reads the tilolang app `name` called: the name its `app.tl` declares, keyed by
    the application id it declares it under (`d-<id>`)."""
    return say(f"apps/tl/{name}", f"d-{app_id(name).replace('.', '-')}")


def app_word(name: str, declared: str, attribute: str | None = None, **args) -> str:
    """What a window of the tilolang app `name` calls its declaration `declared` (a view, or an
    action on its resource type: `check@Task`), or one of the words it says there (`attribute`,
    `w-<slug>`), with `args` placed."""
    key = f"d-{app_id_of(name, declared)}" + (f".{attribute}" if attribute else "")
    return say(f"apps/tl/{name}", key, window_language(name), **args)


# --- /proc --------------------------------------------------------------------

def descendants(pid: int) -> list[int]:
    """Every process below `pid`, read off each process's parent in `/proc/*/stat`: a kernel
    built without `/proc/PID/task/*/children` (a VM's) still has those."""
    below: dict[int, list[int]] = {}
    for stat in Path("/proc").glob("[0-9]*/stat"):
        try:
            # The fields after the command name, which may hold spaces and parentheses.
            fields = stat.read_text().rsplit(")", 1)[1].split()
        except (OSError, IndexError):
            continue
        below.setdefault(int(fields[1]), []).append(int(stat.parent.name))
    out, pending = [], [pid]
    while pending:
        for child in below.get(pending.pop(), []):
            out.append(child)
            pending.append(child)
    return out


def read_proc(path: str) -> bytes | None:
    """What `/proc` entry `path` holds, read as the process's own owner would read it.

    A session holding the person's identity keys turns `PR_SET_DUMPABLE` off, so the kernel
    hands its `/proc` entry to nobody but root: what keeps another process from reading its
    keys also keeps a test from reading its command line, its namespaces or its maps. `sudo -n`
    is tried once for those, as [`vulkan_drivers`] does for the maps."""
    try:
        return Path(path).read_bytes()
    except OSError:
        result = subprocess.run(["sudo", "-n", "cat", path], capture_output=True)
        return result.stdout if result.returncode == 0 else None


def read_proc_link(path: str) -> str | None:
    """What the `/proc` symbolic link `path` names, as [`read_proc`] reads an entry."""
    try:
        return os.readlink(path)
    except OSError:
        result = subprocess.run(["sudo", "-n", "readlink", path], text=True, capture_output=True)
        return result.stdout.strip() if result.returncode == 0 else None


def environ(pid: int) -> dict:
    raw = read_proc(f"/proc/{pid}/environ")
    if raw is None:
        return {}
    pairs = (item.split(b"=", 1) for item in raw.split(b"\0") if b"=" in item)
    return {k.decode(errors="replace"): v.decode(errors="replace") for k, v in pairs}


def exe(pid: int) -> str:
    return read_proc_link(f"/proc/{pid}/exe") or ""


def cmdline(pid: int) -> list[str]:
    raw = read_proc(f"/proc/{pid}/cmdline")
    if raw is None:
        return []
    return raw.decode(errors="replace").split("\0")


def namespaces(pid: int) -> dict:
    return {ns: read_proc_link(f"/proc/{pid}/ns/{ns}") for ns in ("user", "mnt", "pid")}


def vulkan_drivers(pid: int) -> list[str] | None:
    """The Vulkan drivers mapped into `pid`, or None when its maps are not
    readable (a non-dumpable process `sudo -n` cannot read either)."""
    raw = read_proc(f"/proc/{pid}/maps")
    if raw is None:
        return None
    return sorted({m for m in re.findall(r"libvulkan_[a-z_]+\.so", raw.decode(errors="replace"))})


def switches(pid: int) -> dict[str, int]:
    """Context switches of each thread of `pid`, by `tid comm`."""
    out = {}
    for task in Path(f"/proc/{pid}/task").glob("*"):
        try:
            comm = (task / "comm").read_text().strip()
            total = sum(
                int(line.split()[1])
                for line in (task / "status").read_text().splitlines()
                if line.startswith(("voluntary_ctxt_switches", "nonvoluntary_ctxt_switches"))
            )
            out[f"{task.name} {comm}"] = total
        except OSError:
            pass
    return out


def host_pids(session_pid: int) -> list[int]:
    """The tilolang hosts of the session: the runtime's binary started with a process link,
    where a window of it runs as a spare bound to its app (`TILO_TILOLANG_SPARE`) and is no
    host."""
    hosts = []
    for pid in descendants(session_pid):
        if not exe(pid).endswith("/bin/tilolang-process"):
            continue
        env = environ(pid)
        if "TILO_SVC_PROCESS_FD" in env and "TILO_TILOLANG_SPARE" not in env:
            hosts.append(pid)
    return hosts


# --- checks ---------------------------------------------------------------------

def check_registry(session: Session) -> dict:
    # A cold query starts the index's refresh and may answer before it has
    # every application (docs/headless-testing.md): ask again until it does.
    found = {}
    for name in APPS:
        hits = until(f"{app_id(name)} among the session's applications", lambda: [
            a for a in session.actions(app_id(name))
            if address(a) == (f"app.{app_id(name)}", "open")
        ], 30, 0.5)
        found[app_id(name)] = {"title": hits[0]["resource"]["label"]}
    return found


def launch_all(session: Session) -> dict:
    for name in APPS:
        session.open(app_id(name))
    def admitted():
        windows = {w.get("app_id"): w for w in session.windows()}
        return windows if all(app_id(n) in windows for n in APPS) else None
    windows = until("every app's window", admitted)
    until("every app answering with its own actions",
          lambda: all(session.answering(app_id(n)) for n in APPS), 30)
    return {
        app_id(n): {"group": windows[app_id(n)]["group"], "tab": windows[app_id(n)]["tab"]}
        for n in APPS
    }


def check_processes(session: Session, session_pid: int) -> dict:
    tree = descendants(session_pid)
    shell = next((p for p in tree if exe(p).endswith("/bin/tilo-session")
                  and "__render-service" not in cmdline(p)), None)
    if shell is None:
        raise Failed(f"no tilo-session among the session's processes: "
                     f"{[(p, exe(p), cmdline(p)[:2]) for p in tree]}")
    render = [p for p in tree if "__render-service" in cmdline(p)]
    shell_ns = namespaces(shell)
    out = {"shell": {"pid": shell, "vulkan": vulkan_drivers(shell)}, "apps": {}}
    out["render_service"] = [{"pid": p, "vulkan": vulkan_drivers(p)} for p in render]
    bound = bound_windows(session)
    for name in APPS:
        procs = [p for p in window_processes(bound, app_id(name)) if p in tree]
        if len(procs) != 1:
            raise Failed(
                f"{app_id(name)} runs in {len(procs)} tilolang window processes: the session "
                f"bound {bound.get(app_id(name), [])} to it, which run "
                f"{window_processes(bound, app_id(name))}")
        pid = procs[0]
        env = environ(pid)
        ns = namespaces(pid)
        own = {k: ns[k] is not None and ns[k] != shell_ns[k] for k in ns}
        if not all(own.values()):
            raise Failed(f"{app_id(name)} shares a namespace with the shell: {ns} vs {shell_ns}")
        out["apps"][app_id(name)] = {
            "pid": pid,
            "exe": exe(pid),
            "spare": env.get("TILO_TILOLANG_SPARE"),
            "own_namespaces": own,
            "vulkan": vulkan_drivers(pid),
        }
    for who in [out["shell"], *out["render_service"], *out["apps"].values()]:
        drivers = who["vulkan"]
        if drivers and any(d != "libvulkan_lvp.so" for d in drivers):
            raise Failed(f"pid {who['pid']} loaded a GPU's Vulkan driver: {drivers}")
    return out


def check_hosts(session: Session, processes: dict, session_pid: int) -> dict:
    """Every app's window is its window alone, a spare that runs none of the app's code: the
    device runs each app's instances in a host of its own, and every window's instance is handed
    to that host."""
    hosts = until("the apps' tilolang hosts", lambda: host_pids(session_pid) or None, 30)
    windows = {info["pid"] for info in processes["apps"].values()}
    if windows & set(hosts):
        raise Failed(f"a window runs an app's own code: {sorted(windows & set(hosts))} of "
                     f"{sorted(hosts)}")
    for app, seen in processes["apps"].items():
        env = environ(seen["pid"])
        if env.get("TILO_TILOLANG_SPARE") != "1" or "TILO_APP_MODULE" in env:
            raise Failed(f"{app}'s window holds its own data: it is no spare window bound to it")
    def handed():
        lines = log_lines(session, "tilolang instance handed over")
        apps = {line.get("package_id") for line in lines}
        return lines if all(app in apps for app in processes["apps"]) else None
    lines = until("every window's instance handed to its host", handed, 30)
    return {"hosts": hosts, "handed": len(lines)}


def png_rgb(path: Path) -> tuple[int, int, int, bytes]:
    """A snapshot's width, height, channels and decoded pixels."""
    data = path.read_bytes()
    pos, width, height, channels, packed = 8, 0, 0, 0, bytearray()
    while pos + 12 <= len(data):
        length = struct.unpack(">I", data[pos:pos + 4])[0]
        kind, payload = data[pos + 4:pos + 8], data[pos + 8:pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            width, height, depth, colour = struct.unpack(">IIBB", payload[:10])
            channels = {2: 3, 6: 4}.get(colour, 0) if depth == 8 else 0
        elif kind == b"IDAT":
            packed += payload
    if not channels:
        raise Failed(f"{path} is no 8-bit RGB(A) PNG")
    raw, stride = zlib.decompress(bytes(packed)), width * channels
    out, above, offset = bytearray(), bytearray(stride), 0
    for _ in range(height):
        kind, row = raw[offset], bytearray(raw[offset + 1:offset + 1 + stride])
        offset += stride + 1
        for i in range(stride):
            left = row[i - channels] if i >= channels else 0
            corner = above[i - channels] if i >= channels else 0
            if kind == 1:
                row[i] = (row[i] + left) & 0xff
            elif kind == 2:
                row[i] = (row[i] + above[i]) & 0xff
            elif kind == 3:
                row[i] = (row[i] + (left + above[i]) // 2) & 0xff
            elif kind == 4:
                p = left + above[i] - corner
                pa, pb, pc = abs(p - left), abs(p - above[i]), abs(p - corner)
                row[i] = (row[i] + (left if pa <= pb and pa <= pc else above[i] if pb <= pc else corner)) & 0xff
        out += row
        above = row
    return width, height, channels, bytes(out)


def window_pixels(shot: tuple[int, int, int, bytes], rect: list[int],
                  margin: int = 0) -> bytes:
    """The pixels of `rect`, `[x, y, width, height]` on the desktop, in the snapshot `shot`, less
    a `margin` of its border on every side: a window's focus ring and the edge it shares with the
    window beside it stand there, and they are the shell's, not what its app shows."""
    width, height, channels, pixels = shot
    x, y, w, h = rect
    x, y, w, h = x + margin, y + margin, w - 2 * margin, h - 2 * margin
    x0, y0, x1, y1 = max(x, 0), max(y, 0), min(x + w, width), min(y + h, height)
    if x1 - x0 < 64 or y1 - y0 < 64:
        raise Failed(f"a window at {rect} is not on the {width}x{height} desktop to be seen")
    return b"".join(pixels[(row * width + x0) * channels:(row * width + x1) * channels]
                    for row in range(y0, y1))


def search_beside(session: Session, title: str, beside: bool = True) -> None:
    """Open what is called `title` in a window of its own, as a person does: search
    (Super+Space), its name typed with it, and Ctrl+Enter on its row; without `beside`, Enter
    opens it where its app shows it."""
    # A search a step before this left open keeps what was typed in it: a person closes it, then
    # opens the search on these words.
    overlays = (session.state_dump().get("chrome") or {}).get("overlays") or {}
    if overlays.get("search"):
        session.invoke("so.tilo.session", SHELL_RESOURCE, "search", {})
    # A person presses Super and Space and types the name in one motion: the letters that arrive
    # before the palette's field takes the keyboard are the search's.
    session.control({"op": "key_down", "key": "Super"})
    session.control({"op": "key", "key": "Space"})
    session.control({"op": "key_up", "key": "Super"})
    session.control({"op": "type", "text": title})
    # The palette opens with the person's last query in its field, so the name typed after the
    # chord lands behind it. The field reports every change to the search: the search is asked
    # for this name exactly, as the field's last change would ask.
    def landed():
        answer = session.control({"op": "search_rows"})["answer"]
        if answer["query"] == title or answer["query"].endswith(title):
            return answer
        return None
    answer = until(f"the search's field to hold {title!r}", landed, 30)
    if answer["query"] != title:
        session.invoke("so.tilo.session", SHELL_RESOURCE, "search", {"query": title})
    seen = {}
    def settled():
        answer = session.control({"op": "search_rows"})["answer"]
        seen.update(answer)
        if answer["query"] != title or answer["searching"]:
            return None
        rows = answer["rows"]
        index = next((i for i, row in enumerate(rows) if row["title"] == title
                      and "window" not in (row.get("kind") or "").lower()), None)
        return (index, rows) if index is not None else None
    try:
        index, rows = until(f"search's row for {title!r}", settled, 30)
    except Failed:
        listed = [(row.get("title"), row.get("kind")) for row in seen.get("rows") or []]
        raise Failed(f"search's row for {title!r}: query {seen.get('query')!r}, asking "
                     f"{seen.get('searching')}, rows {listed}") from None
    # The rows stand still now, so the arrows walk to this one as a person walks them; the keys
    # typed before the palette's field takes the keyboard wait for it.
    for _ in range(index):
        session.control({"op": "key", "key": "ArrowDown"})
    if not beside:
        session.control({"op": "key", "key": "Enter"})
        return
    session.control({"op": "modifiers", "ctrl": True})
    try:
        session.control({"op": "key", "key": "Enter"})
    finally:
        session.control({"op": "modifiers", "ctrl": False})


def check_windows(session: Session, processes: dict, session_pid: int, out: Path) -> dict:
    """A second window of Tasks, opened from search as a person opens one, is a window of the
    process Tasks' first window is, and its instance runs in the host the first one's does. A
    task typed into the first window shows in the second at once, and each window names the
    controls of its own content: a tool or an assistive technology pressing one presses the
    window it stands in."""
    tasks = app_id("tasks")
    first = [w for w in session.windows() if w.get("app_id") == tasks]
    if len(first) != 1:
        raise Failed(f"{tasks} shows {len(first)} windows before a second is asked for")
    hosts = host_pids(session_pid)
    def handed() -> int:
        return len([line for line in log_lines(session, "tilolang instance handed over")
                    if line.get("package_id") == tasks])
    before_handed = handed()
    search_beside(session, app_name("tasks"))
    windows = until(f"a second window of {tasks}", lambda: (lambda shown: shown if len(shown) == 2
                    else None)([w for w in session.windows() if w.get("app_id") == tasks]), 30)
    until("the second window's instance handed to the host", lambda: handed() > before_handed, 30)
    procs = window_processes(bound_windows(session), tasks)
    if procs != [processes["apps"][tasks]["pid"]]:
        raise Failed(f"{tasks}'s second window started another process: {procs}")
    if host_pids(session_pid) != hosts:
        raise Failed(f"{tasks}'s second window's instance runs elsewhere: hosts {hosts} became "
                     f"{host_pids(session_pid)}")
    def shot(name: str | None) -> list[bytes]:
        """Each window in front in turn, as it shows then: the strip shows one at a time. Without a
        `name` nothing is captured: the pass only brings each window forward."""
        seen = []
        for i, window in enumerate(windows):
            focus(session, window)
            time.sleep(1.0)
            if name is None:
                continue
            # Read once the session says the window is drawn: a window the compositor has not
            # mapped yet has no rect to capture.
            rect = until(f"window {window['tab']} to be drawn",
                         lambda: drawn_window(session, window["tab"]), 30)["rect"]
            path = out / f"tasks-window-{i}-{name}.png"
            session.control_cmd("snapshot", str(path))
            # The window's own pixels: its border and the edge beside the next window are the
            # shell's, and they change as the strip draws it in front, not as its app shows.
            seen.append(window_pixels(png_rgb(path), rect, margin=24))
        return seen
    # A window brought forward stands where the strip's pan puts it: this pass settles where each
    # stands. What a tool reads of the windows — the controls each names — is the same two passes
    # apart while nothing happens, so an edit is the only thing left to see. The windows' chrome
    # animates as they come forward, so the captures below are not held to standing still.
    shot(None)
    # A pointer left over a window's edge shows a tooltip, and panning the strip moves another
    # control under it: the pointer waits over the desktop's corner, where nothing hovers.
    session.control({"op": "pointer_move", "x": 1276, "y": 796})
    time.sleep(0.5)

    def stable_controls() -> list[list[str]]:
        last = [window_controls(session, w) for w in windows]
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            time.sleep(0.5)
            now = [window_controls(session, w) for w in windows]
            if now == last:
                return now
            if time.monotonic() > deadline:
                raise Failed(f"{tasks}'s windows do not settle: their controls keep changing: "
                             f"{(last, now)}")
            last = now
        raise Failed(f"{tasks}'s windows do not settle: their controls keep changing")
    first = stable_controls()
    time.sleep(1.0)
    if [window_controls(session, w) for w in windows] != first:
        raise Failed(f"{tasks}'s windows change while nothing happens: nothing could tell an edit")
    before = shot("before")
    # Typed into the first window's own field, as a person adds a task there: the entry at its
    # list's foot takes the keyboard when it is pressed, and keeps it as the task is written.
    entry = app_word("tasks", "home", "w-new-task-for-today")
    press_in(session, windows[0], entry)
    time.sleep(0.5)
    session.control({"op": "type", "text": "Water the plants"})
    session.control({"op": "key", "key": "Enter"})
    after = until("the task in both of Tasks' windows", lambda: (lambda now: now if all(
        a != b for a, b in zip(now, before)) else None)(shot("after")), 30, 1.0)
    # Then into the second: the workspace's committed read of the first task reached both
    # instances, and each still sends what its person does next.
    press_in(session, windows[1], entry)
    time.sleep(0.5)
    session.control({"op": "type", "text": "Call the plumber"})
    session.control({"op": "key", "key": "Enter"})
    until("the second task in both of Tasks' windows", lambda: (lambda now: now if all(
        a != b for a, b in zip(now, after)) else None)(shot("next")), 30, 1.0)
    # What each window offers by name, listed while it is the one in front: the shell names the
    # controls of the window an app drew, so a window whose instance is not a tab of the shell's
    # names nothing of its content at all.
    typed = ["Water the plants", "Call the plumber"]
    listed = {}
    for window in windows:
        names = window_controls(session, window)
        listed[str(window["tab"])] = names
        missing = [title for title in typed if title not in names]
        if missing:
            raise Failed(f"{tasks}'s window {window['tab']} names no control of its own: "
                         f"{missing} not among the controls it lists: {names}")
    return {"windows": [{"group": w["group"], "tab": w["tab"]} for w in windows],
            "controls": listed,
            "process": procs[0], "host": hosts[0], "changed": len(after)}


def check_titles(session: Session, out: Path) -> dict:
    """Each tab is named by what its window shows, not by its app: the two windows of Tasks read
    Today, the place both stand on, where both read Tasks, the app's name, before. A person reads
    which page a window is at without opening it, and the app's own glyph says which app it is."""
    tasks = app_id("tasks")
    found = [w for w in session.windows() if w.get("app_id") == tasks]
    if len(found) != 2:
        raise Failed(f"{tasks} shows {len(found)} windows, not the two this check reads")
    titles = {w["tab"]: w.get("title") for w in found}
    today = tasks_place("today")
    if set(titles.values()) != {today}:
        raise Failed(f"{tasks}'s tabs read {titles}: a tab names its app, not the page its window "
                     f"shows (both windows stand on Tasks' Today)")
    # Both tabs as the strip shows them, each window in front in turn: titles-*.png.
    for index, (tab, title) in enumerate(titles.items()):
        window = next(w for w in found if w.get("tab") == tab)
        focus(session, window)
        time.sleep(1.0)
        session.control_cmd("snapshot", str(out / f"titles-window-{index}.png"))
    return {"titles": {str(tab): title for tab, title in titles.items()},
            "page": today, "app_name": app_name("tasks")}


def in_front(session: Session, window: dict) -> None:
    """Bring `window` to the front and read the session once it has drawn the window there: a
    window's controls are published with the frames it draws in front, so a listing taken on the
    press that brought it forward still holds the window the press came from's.

    The strip pans the window into view: its place holds still, twice over, before what it draws
    is read, since a read mid-pan holds the controls of where it stood."""
    focus(session, window)
    until(f"window {window['tab']} in front", lambda: any(
        shown.get("tab") == window["tab"] and shown.get("active")
        for shown in session.windows()), 30)

    def rect() -> list[int] | None:
        row = next((shown for shown in session.windows() if shown.get("tab") == window["tab"]),
                   None)
        return None if row is None else row.get("rect")

    last = rect()
    if last is not None:
        still = 0
        deadline = time.monotonic() + 20
        while still < 2:
            if time.monotonic() > deadline:
                raise Failed(f"window {window['tab']}'s place to settle")
            time.sleep(0.1)
            now = rect()
            still = still + 1 if now == last else 0
            last = now
    # The window's place standing still over two reads is the session drawing it in front: the
    # controls are read from the pass that drew it there, never from the one before.


def press_in(session: Session, window: dict, name: str) -> None:
    """Press the control `name` the window in front draws, as a tool or an agent presses a
    control: `window` is brought forward first, so the press reaches its control and never another
    window's of that name. A control the window's chrome draws outside its own content — the
    sidebar toggle of a narrow window — is found by its name wherever it stands, as the session
    presses the window in front's."""
    in_front(session, window)
    def offered() -> bool:
        return any(control.get("name") == name and control.get("rect")
                   for control in session.targets(names=[name]))
    try:
        until(f"{name!r} offered with window {window['tab']} in front", offered, 30)
    except Failed:
        raise Failed(f"{name!r} offered with window {window['tab']} in front: the window names "
                     f"{window_controls(session, window)}") from None
    session.click_named(name)


def tasks_titles(session: Session) -> list[str]:
    """What the tabs of Tasks' windows read, in the strip's order."""
    return sorted(w.get("title") for w in session.windows() if w.get("app_id") == app_id("tasks"))


def check_record_open(session: Session, out: Path) -> dict:
    """A task no window shows opens from search. With a window of Tasks on Today, Enter on an
    Inbox task's row opens it where Tasks shows it: a window of Tasks goes to the Inbox, chooses
    the task's row and, where the window is too narrow to show the page beside the list, shows it
    when the row is pressed there, comes forward with its tab named by the task, and no window is
    added. Ctrl+Enter on the row then opens a window of its own beside it, as Ctrl+Enter opens an
    app's, showing the task's page, in front and named by the task."""
    tasks = app_id("tasks")
    title = "Book the ferry"
    def tasks_windows() -> list[dict]:
        return [w for w in session.windows() if w.get("app_id") == tasks]
    def shows_page(window: dict) -> None:
        # The task's page stands in the window: the controls of its fields, which its row has
        # not — the entry that breaks the task into subtasks among them.
        field = app_word("tasks", "task_page", "w-add-a-subtask")
        names: list[str] = []
        def shows_task() -> bool:
            names[:] = window_controls(session, window)
            # The entry's name may carry what it adds after its words, as the app walk's prefix
            # match allows.
            return any(name == field or name.startswith(field + " ") for name in names)
        try:
            until(f"window {window['tab']} showing the page of {title!r}", shows_task, 12)
        except Failed:
            # A narrow window whose places stand behind its toggle opens the record's place and
            # its row, and the row shows the page where it stands: pressed where it stands, as
            # the app walk presses a row. Its tab carries the same words in the strip above, so
            # the press reaches the one drawn lowest — the row in the list.
            rows = [target for target in session.targets(names=[title]) if target.get("rect")]
            if rows:
                x, y, w, h = max(rows, key=lambda target: target["rect"][1])["rect"]
                focus(session, window)
                session.control({"op": "click_at", "x": x + w / 2, "y": y + h / 2})
            try:
                until(f"window {window['tab']} showing the page of {title!r}", shows_task, 30)
            except Failed:
                raise Failed(f"window {window['tab']} named {title!r} shows no task's page: "
                             f"{names}") from None
    before = tasks_windows()
    # One window stands on Today, where the task's row shows and the search takes it: the other
    # may stand on a task picked from its row's menu since.
    if not any(w.get("title") == tasks_place("today") for w in before):
        raise Failed(f"no window of Tasks stands on Today: {before}")
    made = until("Tasks' new_task", lambda: app_action(session, tasks, "new_task", "Document"))
    invoke_found(session, made, {"title": title})
    search_beside(session, title, beside=False)
    shown = until(f"a window of Tasks named {title!r}", lambda: next(
        (w for w in tasks_windows() if w.get("title") == title and w.get("active")), None), 30)
    if len(tasks_windows()) != len(before):
        raise Failed(f"Enter opened another window: {tasks_windows()}")
    time.sleep(1.0)
    session.control_cmd("snapshot", str(out / "record-open-in-place.png"))
    shows_page(shown)
    search_beside(session, title)
    def opened_beside() -> dict | None:
        new = [w for w in tasks_windows() if w["tab"] not in {b["tab"] for b in before}]
        return new[0] if len(new) == 1 and new[0].get("title") == title else None
    try:
        beside = until(f"a window of its own named {title!r}", opened_beside, 30)
    except Failed as error:
        raise Failed(f"{error}; Tasks' windows were {before} and are {tasks_windows()}") from None
    if not beside.get("active"):
        raise Failed(f"the window opened for the task is not in front: {beside}")
    time.sleep(1.0)
    session.control_cmd("snapshot", str(out / "record-open-beside.png"))
    shows_page(beside)
    return {"in_place": {"tab": shown["tab"], "title": shown.get("title")},
            "beside": {"tab": beside["tab"], "title": beside.get("title")},
            "titles": tasks_titles(session)}


def window_of(session: Session, app: str, title: str | None = None) -> dict:
    """The first window of `app` on the shell, the one titled `title` when given; a failure that
    names the windows the shell holds instead."""
    shown = session.windows()
    found = next((w for w in shown if w.get("app_id") == app
                  and (title is None or w.get("title") == title)), None)
    if found is None:
        held = [(w.get("app_id"), w.get("title")) for w in shown]
        raise Failed(f"no window of {app}" + (f" titled {title!r}" if title else "")
                     + f" on the shell, which holds {held!r}")
    return found


def check_places(session: Session, out: Path) -> dict:
    """A window grouped beside another reaches its places: where the window is narrow enough to
    keep its sidebar behind its own toggle, the toggle shows them — pressed by name, as a tool
    presses a control, even though another window goes by that name too — and Inbox chosen there
    takes that window to the Inbox while the other stays where it was. A window wide enough keeps
    its places open, and Inbox is pressed there."""
    tasks = app_id("tasks")
    inbox, today = tasks_place("inbox"), tasks_place("today")
    window = window_of(session, tasks, today)
    def tabs() -> dict[str, str]:
        return {w["tab"]: w.get("title") for w in session.windows() if w.get("app_id") == tasks}

    others = {tab: title for tab, title in tabs().items() if tab != window["tab"]}
    # A person whose window keeps its places open chooses one where it stands; one whose places
    # the window hides behind its toggle shows them first.
    focus(session, window)
    show = toolkit_word("tasks", "window-toolbar-show-sidebar")
    hide = toolkit_word("tasks", "window-toolbar-hide-sidebar")
    # The window's places are its app's to draw, a moment after its frame lands: wait for the
    # place or for the toggle that keeps the sidebar open or shut, rather than read the window as
    # one with none.
    def offered():
        names = window_controls(session, window)
        return names if inbox in names or show in names or hide in names else None
    names = until(f"window {window['tab']} to offer its places or their toggle", offered, 30)
    if inbox not in names and show in names:
        press_in(session, window, show)
        names = until(f"window {window['tab']}'s sidebar", offered, 30)
    if inbox not in names:
        # The places stand in a list a window tall: turn the wheel over the sidebar until the
        # place shows, as a person reaching the one below does.
        drawn = until(f"window {window['tab']} drawn on the shell to be read",
                      lambda: drawn_window(session, window["tab"]), 30)
        x, y, _, height = drawn["rect"]
        for _ in range(8):
            if inbox in window_controls(session, window):
                break
            session.control({"op": "scroll", "x": x + 24, "y": y + height / 2, "dy": -400})
            time.sleep(0.2)
    time.sleep(1.0)
    session.control_cmd("snapshot", str(out / "places-sidebar.png"))
    press_in(session, window, inbox)
    _ = until(f"window {window['tab']} on the Inbox, the other windows as they were",
              lambda: (seen := tabs()).get(window["tab"]) == inbox
              and all(seen.get(tab) == title for tab, title in others.items()), 30)
    time.sleep(1.0)
    session.control_cmd("snapshot", str(out / "places-inbox.png"))
    return {"titles": tabs()}


def drawn_window(session: Session, tab) -> dict | None:
    """The shell's row of the window `tab` once the session says the window is drawn: the
    compositor placed it on a display (`rect`) and its client committed a frame (`frames`). A
    tab is on the shell as soon as its app opened the window, and the compositor maps the window
    when its first buffer arrives, so a row whose `rect` is null is a window nothing has drawn
    yet. A tool reads a window once the session reports it drawn, never on a timer's guess."""
    row = next((shown for shown in session.windows() if shown.get("tab") == tab), None)
    if row is None or not row.get("rect") or not row.get("frames"):
        return None
    return row


def window_controls(session: Session, window: dict) -> list[str]:
    """The controls the shell names in `window`, with the window in front: what its app drew of its
    own content — its rows, its lists — named where the window stands."""
    in_front(session, window)
    drawn = until(f"window {window['tab']} drawn on the shell to be read",
                  lambda: drawn_window(session, window["tab"]), 30)
    x, y, width, height = drawn["rect"]
    # Sorted: what a window names is its set of controls, and the order the session lists them in
    # follows which one was under the pointer or drawn last, not what the window offers.
    return sorted(target["name"] for target in session.targets()
                  if x <= target["rect"][0] < x + width and y <= target["rect"][1] < y + height)


def today_shown(session: Session, out: Path, name: str) -> bytes:
    """Today's window in front, as it shows now, captured as today-`name`.png: its pixels."""
    today = app_id("today")
    window = window_of(session, today)
    focus(session, window)
    until(f"window {window['tab']} drawn on the shell to be read",
          lambda: drawn_window(session, window["tab"]), 30)
    # The frame that shows the window in front, drawn before its picture is taken.
    time.sleep(1.0)
    rect = drawn_window(session, window["tab"])["rect"]
    path = out / f"today-{name}.png"
    session.control_cmd("snapshot", str(path))
    return window_pixels(png_rgb(path), rect)


def hold_today(session: Session, out: Path, held: list[bytes]) -> dict:
    """Capture Today's window before Tasks holds a task, into `held`."""
    held.append(today_shown(session, out, "before"))
    return {"before": str(out / "today-before.png")}


def named(session: Session) -> list[str]:
    """The controls the shell names now, by the names a tool presses them by."""
    return [target["name"] for target in session.targets()]


def check_today(session: Session, out: Path, before: bytes) -> dict:
    """Today's Tasks card, which held nothing before Tasks held a task, shows the tasks typed
    into Tasks' Today since: Today reads them from Tasks' own record, live, and its window names
    them as its own controls. Two of them are finished in Tasks: one by its box, the other from its
    row's menu, opened where the row stands and run by the command a tool presses by name, both
    access in Tasks' history. Its "Morning cleanup" is a control of that window too: it runs
    Today's action on Tasks' record, so it is found by that action and that record's kind and
    pressed where it stands, as a tool or an assistive technology presses it: with tasks done in
    Tasks it clears them and files "Morning: 2 done" in Notes, or asks the person's leave to
    change those two apps, which this check denies: an app's change of another app is made only
    with the person's leave (`docs/architecture/apps.md`)."""
    today = app_id("today")
    held = ["Water the plants", "Call the plumber"]
    # What Today's window offers by name: the card's rows, read off Tasks' record, and the
    # cleanup its header shows.
    focus(session, window_of(session, today))
    until("Tasks' tasks in Today's card", lambda: (lambda shown: shown if all(
        title in shown for title in held) else None)(named(session)), 30)
    cleanup = doing(session, "today", "morning_cleanup")
    done = mark_done(session, held[0])
    menu = menu_complete(session, held[1])
    # The tasks the two checks above finished: what the cleanup counts, in the words Today files
    # its note with in the person's language.
    finished = 2
    note = app_word("today", "morning_cleanup@todo.Tasks", "w-morning-done", n=finished)
    allow, deny = (say("crates/desktop/session", key) for key in ("portal-allow-once", "portal-deny"))
    # The sheet the session puts up names what the app asks to do, and offers Allow, whose
    # answer may be for once, for the session or always: the check looks for any of them.
    asking = [allow, say("crates/desktop/session", "portal-allow")]
    named_before = named(session)
    # The cleanup, pressed on Today's window: the app runs it, which either files its note in
    # Notes and clears the tasks done, or asks the person's leave for the two apps it changes.
    session.click_doing(cleanup)

    def ran():
        shown = named(session)
        # The cleanup either runs — the note it files is said, or the tasks it cleared left the
        # windows that listed them — or it asks the person's leave first.
        if note in shown or not any(title in shown for title in held):
            return "answered"
        return "consent" if any(words in shown for words in asking) else None
    try:
        how = until("Today's cleanup to run", ran, 30)
    except Failed:
        shown = named(session)
        # What the window offers now: the cleanup's control and the tasks it should clear say
        # whether the press missed the action or the action refused, and the consent words
        # whether it asked without the sheet being read.
        raise Failed(
            f"Today's cleanup did not run: the window names "
            f"{[name for name in shown if name in held or 'Morning' in name]}, the consent "
            f"words {[words for words in asking if words in shown]}, and {len(shown)} controls"
        ) from None
    denied = 0
    if how == "consent":
        # Each question the cleanup asks is denied, as a person who gives no leave answers it.
        quiet = time.monotonic() + 3
        while time.monotonic() < quiet:
            if any(words in named(session) for words in asking):
                session.click_named(deny)
                denied += 1
                quiet = time.monotonic() + 3
            time.sleep(0.3)
        for title in (title for title in held if title in named_before):
            if title not in named(session):
                raise Failed(f"{title!r} left Tasks without the note Morning cleanup files")
        if note in named(session):
            raise Failed("the note is named without the change it describes")
    # What the person sees of it, as the pictures the shell drew before and after.
    after = today_shown(session, out, "after")
    width = 4  # a snapshot holds RGBA pixels
    moved = sum(1 for i in range(0, min(len(after), len(before)), width)
                if after[i:i + width] != before[i:i + width]) / max(1, len(before) // width)
    return {"before": str(out / "today-before.png"), "after": str(out / "today-after.png"),
            "note": note if how == "answered" else None,
            "asked_consent": how == "consent", "denied": denied, "controls": len(named_before),
            "moved": round(moved, 3), "done": done, "menu": menu}


# The task Tasks holds when the session stops, which Today's card lists after it starts again.
KEPT_TASK = "Book the dentist"


def keep_task(session: Session) -> dict:
    """Type a task into the window of Tasks on Today, due there and not done, and see it list it:
    what Tasks' record holds when the session stops."""
    tasks = app_id("tasks")
    window = window_of(session, tasks, tasks_place("today"))
    press_in(session, window, app_word("tasks", "home", "w-new-task-for-today"))
    time.sleep(0.5)
    session.control({"op": "type", "text": KEPT_TASK})
    session.control({"op": "key", "key": "Enter"})
    until(f"{KEPT_TASK!r} in Tasks' window", lambda: KEPT_TASK in window_controls(session, window), 30)
    return {"task": KEPT_TASK}


def check_reopened(session: Session, out: Path) -> dict:
    """The session started again on the state the first start left, and Today opened in it:
    Today's Tasks card lists the task Tasks' record held before the stop. Today reads what that
    record already holds when it opens, not only what arrives while it is open."""
    today = app_id("today")
    window = session.launch(today)
    until(f"{KEPT_TASK!r} in Today's card", lambda: KEPT_TASK in window_controls(session, window), 60)
    today_shown(session, out, "reopened")
    return {"task": KEPT_TASK, "window": {"group": window["group"], "tab": window["tab"]},
            "shot": str(out / "today-reopened.png")}


def mark_done(session: Session, title: str) -> dict:
    """Mark the task `title` done by its box in Tasks' window, pressed by name as a screen reader
    or an agent presses it: the box is a checkbox of its own, named for what it does. The workspace
    takes the change, so it stands in Tasks' history; a change it refused would leave none."""
    tasks = app_id("tasks")
    focus(session, window_of(session, tasks))
    box = say("crates/ui/ui-base", "list-row-check", window_language("tasks"), title=title)
    session.wait_target(box)
    before = history_total(session, "tasks")
    refused = len([line for line in session.log().splitlines()
                   if "a change the workspace refuses" in line and tasks in line])
    session.click_named(box)
    after = until(f"{title!r} done in Tasks' history",
                  lambda: (lambda t: t if t > before else None)(history_total(session, "tasks")), 15)
    if len([line for line in session.log().splitlines()
            if "a change the workspace refuses" in line and tasks in line]) > refused:
        raise Failed(f"the workspace refused {title!r} marked done")
    return {"box": box, "history": [before, after]}


def menu_complete(session: Session, title: str) -> dict:
    """A task's row menu, opened where the row stands, and the command in it a tool presses by
    name as a screen reader presses it: Complete marks the task done, the menu closes on it, and
    the change stands in Tasks' history — the workspace took it. Nothing of the window may name
    Complete before the menu opens, so the press reaches the menu's command and no button of a
    page that says the same word."""
    tasks = app_id("tasks")
    focus(session, window_of(session, tasks))
    session.wait_target(title)
    # A row's own command: every task's menu offers it, so its identity names the action and not
    # the row it stands on. It is pressed here where the one open menu draws it, by the words it
    # reads in — the check that nothing else of the window offers those words is below.
    complete = app_word("tasks", "check@Task", "w-complete")
    shown = named(session)
    if complete in shown:
        raise Failed(f"the window names {complete} before {title!r}'s menu opens: {shown}")
    session.click_named(title, verb="show-context-menu")
    session.wait_target(complete)
    before = history_total(session, "tasks")
    session.click_named(complete)
    after = until(f"{title!r} completed from its menu in Tasks' history",
                  lambda: (lambda t: t if t > before else None)(history_total(session, "tasks")), 15)
    # The window list names what the window's last frame drew: the menu is gone from the frame the
    # window draws after the press, which a slow renderer may draw after the history grew.
    until(f"{title!r}'s menu to close after {complete}",
          lambda: not any(target["name"] == complete for target in session.targets()), 5)
    return {"task": title, "command": complete, "history": [before, after]}


def invoke_found(session: Session, found: dict, args: dict | None = None) -> dict:
    """Invoke the action the listing printed, as the tools do: its own provider and address."""
    return session.invoke_row(found, args)


def history_total(session: Session, name: str) -> int:
    history = until(f"{app_id(name)}'s history action",
                    lambda: app_operation(session, app_id(name), "history"))
    answer = invoke_found(session, history)
    try:
        return answer["Completed"]["output"]["value"]["total"]
    except (KeyError, TypeError):
        raise Failed(f"{app_id(name)}'s history answered without a total: {json.dumps(answer)}") from None


def check_actions(session: Session) -> dict:
    try:
        return actions_listed(session)
    except Failed as failed:
        # A listing that never settles is a catalogue whose revision moves under every page: the
        # broker's own log says how often and where it moved, and which app's surface took it.
        def counted(pattern: str, key: str) -> dict:
            counts = {}
            for line in log_lines(session, pattern):
                counts[line.get(key)] = counts.get(line.get(key), 0) + 1
            return counts
        moved_actions = {}
        for line in ANSI.sub("", session.log()).splitlines():
            if "action surface changed" not in line:
                continue
            found = re.search(r"changed=\[(.*?)\]", line)
            for action in (found.group(1).split(", ") if found else []):
                moved_actions[action] = moved_actions.get(action, 0) + 1
        raise Failed(
            f"{failed}\n  the catalogue's revision moved: directory roots "
            f"{counted('action directory roots changed', 'cause')}, surfaces "
            f"{counted('published surfaces changed', 'cause')}, changed surfaces by app "
            f"{counted('action surface changed', 'app')}, unchanged republications by app "
            f"{counted('an unchanged action surface republished', 'app')}, actions that moved "
            f"{dict(sorted(moved_actions.items(), key=lambda it: -it[1])[:8])}") from None


def actions_listed(session: Session) -> dict:
    out = {}
    news = {name: action for name, action in
            [("notes", "new_note"), ("chat", "new_channel"), ("tasks", "new_task")]}
    for name in APPS:
        published = until(
            f"{app_id(name)}'s actions",
            lambda: [a for a in session.actions(app_id(name))
                     if a.get("app_id") == app_id(name) and address(a)],
        )
        out[app_id(name)] = {"published": len(published)}
    for name, title in news.items():
        action = until(f"{app_id(name)}'s {title!r}",
                       lambda: app_action(session, app_id(name), title, "Document"))
        before = history_total(session, name)
        state = invoke_found(session, action)
        after = until(f"{title!r} in {app_id(name)}'s history",
                      lambda: (lambda t: t if t > before else None)(history_total(session, name)), 15)
        out[app_id(name)].update(invoked=title, state=state, history=[before, after])
    return out


def check_history(session: Session) -> dict:
    """The workspace's History lists a change the workspace's store keeps: the task "New task"
    made, a change of Tasks' own record, which the store names by its kind and an id of its own,
    is a row of the feed, said as Tasks did it. The history is a reading the shell publishes
    (`so.tilo.history`'s `workspace.activity`), so the proof reads it as the shell's own history
    view does: as the record of that reading, through the record API, never as an action's
    invocation."""
    tasks = app_id("tasks")
    name = app_name("tasks")
    workspace = shown_workspace(session)

    made = app_word("tasks", "new_task@Tasks")

    def made_in_tasks(entry: dict) -> bool:
        """Whether the change is Tasks' own: the step names the app whose action made it, else
        the row names the app as a person reads it, else it says what Tasks' New task did."""
        app = (entry.get("step") or {}).get("app") or {}
        if app.get("id"):
            return app.get("id") == tasks
        return entry.get("app") == name or entry.get("summary") == made

    seen = {}

    def tasks_rows():
        read = record(session.control, workspace, "so.tilo.history", "workspace.activity")
        shown = next((r.get("value") for r in read.get("records", [])
                      if r.get("record") == "workspace.activity"), None)
        entries = ((shown or {}).get("feed") or {}).get("entries", [])
        seen["entries"] = [(entry.get("summary"), entry.get("change"),
                            ((entry.get("step") or {}).get("app") or {}).get("id"),
                            entry.get("app"))
                           for entry in entries[:12]]
        feed = ((shown or {}).get("feed") or {})
        seen["feed"] = {key: feed.get(key) for key in ("total", "unread", "capped", "pending")}
        seen["summaries"] = [entry.get("summary") for entry in entries]
        rows = [entry for entry in entries if made_in_tasks(entry)]
        return rows or None

    try:
        rows = until("Tasks' change in the workspace's History", tasks_rows, 30)
    except Failed:
        raise Failed(f"Tasks' change in the workspace's History: {seen.get('feed')} "
                     f"{seen.get('entries')} {seen.get('summaries')}") from None
    return {"rows": len(rows),
            "changes": [row["change"] for row in rows if row.get("change")],
            "summaries": [row.get("summary") for row in rows[:3]]}


def shown_workspace(session: Session) -> str:
    """The workspace the session shows: the one its windows stand in, as the shell's dump names
    the workspaces this computer holds."""
    state = session.state_dump()
    held = [row["workspace"] for row in state.get("held_workspaces") or []]
    held = held or [w["id"] for w in (state.get("workspace_tree") or {}).get("workspaces", [])]
    if not held:
        raise Failed("the session shows no workspace")
    return held[0]


def value_of(answer: dict | str):
    try:
        return answer["Completed"]["output"]["value"]
    except (KeyError, TypeError):
        raise Failed(f"an answer without a value: {json.dumps(answer)[:2000]}") from None


def app_operation(session: Session, app: str, operation: str, resource: str | None = None):
    """The action `operation` (`history`, `read`, `activate-window`) the window of `app`
    publishes, by the operation it names whatever language its title reads in. Its application is
    `app` exactly; with `resource`, it is the one published on that resource, as an agent picks
    among the reads an app offers on each of its resources."""
    for row in session.actions(""):
        at = address(row)
        if (row.get("app_id") == app and at is not None and at[1] == operation
                and resource in (None, at[0])):
            return row
    return None


def app_action(session: Session, app: str, declared: str, kind: str | None = None):
    """The action `declared` (`new_task`, as the app's source writes it) that the window of `app`
    publishes, of the kind its effect has when `kind` names one (`View`, `Document`). The action is
    found by the name the app publishes it under — as a native app's verb, which an agent at the
    api calls it by — never by the words its title reads in. Its application is `app` exactly:
    so.tilo.notes never matches so.tilo.notes."""
    for row in session.actions(""):
        at = address(row)
        if (row.get("app_id") == app and at is not None and at[1] == declared
                and kind in (None, row["action"].get("kind"))):
            return row
    return None


def doing(session: Session, name: str, declared: str) -> str:
    """The identity of the control in a window of the tilolang app `name` that runs its action
    `declared` (`morning_cleanup`), as an agent finds it: the app lists the action on the resource
    that publishes it, and the control names exactly that address, wherever the window's
    composition draws it and in whatever language."""
    app = app_id(name)
    listed = until(f"{app}'s {declared}", lambda: app_action(session, app, declared))
    wanted = f"{address(listed)[0]}\x1f{declared}"
    target = until(f"a control doing {app}'s {declared} on {address(listed)[0]}", lambda: next(
        (t for t in session.targets() if t.get("identity") == wanted), None), 30)
    return target["identity"]


def focus(session: Session, window: dict) -> None:
    """Bring the tab of `window` to the front, as the shell's own verb does."""
    session.invoke("so.tilo.session", SHELL_RESOURCE, "focus", {"tab": str(window["tab"])})


def check_activation(session: Session) -> dict:
    """"Show this window" answers for a tilolang app: the window it is the app's own."""
    out = {}
    for app in (app_id("notes"), app_id("tasks")):
        action = until(f"{app}'s 'Show this window'", lambda: app_operation(session, app, "activate-window"))
        out[app] = value_of(invoke_found(session, action))
    if not all(value for value in out.values()):
        raise Failed(f"'Show this window' answers no window: {out}")
    return out


def own_read(session: Session, app: str) -> dict:
    """The read of `app` itself: the one on the resource its "Show this window" stands on, the
    app's own. An app publishes a read on each of its records too (Notes' notebook among them),
    so an agent picks the read by the resource it reads, never by where the listing puts it."""
    own = until(f"{app}'s 'Show this window'",
                lambda: app_operation(session, app, "activate-window"))
    own = address(own)[0]
    return until(f"{app}'s 'Read the content' on {own}",
                 lambda: app_operation(session, app, "read", own))


def check_read(session: Session) -> dict:
    """An agent or a script reads what a tilolang app holds through the API's `read`, as it
    reads a native app's content: the workspace's records, then one of them by its id. Notes'
    notebook is the record of its own kind among them, and its read holds the notebook's notes,
    each named by the id a read takes."""
    action = own_read(session, app_id("notes"))
    answer = value_of(invoke_found(session, action))
    # Notes' notebook, whatever it is labelled: the record of the notebook's own kind. The
    # workspace's notes are records of a kind beside it.
    notebook = next((r for r in answer.get("records", [])
                     if r.get("kind", "").endswith(".Notebook")), None)
    if notebook is None:
        raise Failed(f"the workspace's read lists no notebook of Notes: {json.dumps(answer)[:2000]}")
    kind = notebook["kind"]
    read = value_of(invoke_found(session, action, {"item": notebook["item"]}))
    # The collection of notes: its field listing the notebook's notes, each row a note.
    notes = next((f for f in read.get("fields", {}).values() if isinstance(f, dict)
                  and any(i.get("type") == "Note" for i in f.get("items", []))), {})
    items = notes.get("items") or []
    if read.get("kind") != kind or not items:
        raise Failed(f"Notes' notebook's read holds no notes: {json.dumps(read)[:2000]}")
    # A note read by the id the collection names is the note the notebook lists.
    first = value_of(invoke_found(session, action, {"item": items[0]["item"]}))
    if first.get("item") != items[0]["item"] or not str(first.get("kind", "")).endswith(".Note"):
        raise Failed(f"the notebook names {items[0]['item']} a note, which reads as "
                     f"{first.get('kind')} {first.get('item')}: {json.dumps(first)[:2000]}")
    return {
        "records": len(answer["records"]),
        "notebook": {"label": read.get("label"), "notes": notes.get("count")},
    }


def snapshots(session: Session, windows: dict, out: Path, prefix: str = "") -> dict:
    shots = {}
    for name in APPS:
        w = windows[app_id(name)]
        focus(session, w)
        time.sleep(0.5)
        path = out / f"{prefix}{name}.png"
        session.control_cmd("snapshot", str(path))
        shots[app_id(name)] = str(path)
    return shots


def check_idle(session: Session, processes: dict, session_pid: int, seconds: float = 10.0) -> dict:
    """Every app and the tilolang host that runs the apps' instances, left untouched for 10 s:
    every thread of them sleeps. Nothing animates here and this session reports no per-window
    frame count, so a thread that woke woke for work nobody asked for."""
    time.sleep(3)
    pids = {app: info["pid"] for app, info in processes["apps"].items()}
    hosts = host_pids(session_pid)
    if not hosts:
        raise Failed("no tilolang host runs the apps' instances to be held to the same idle")
    pids.update({f"host {host}": host for host in hosts})
    before = {who: switches(pid) for who, pid in pids.items()}
    time.sleep(seconds)
    out, problems = {}, []
    for who, pid in pids.items():
        after = switches(pid)
        woke = {t: after[t] - before[who].get(t, 0) for t in after if after[t] != before[who].get(t, 0)}
        out[who] = {"switches": sum(woke.values()), "threads": woke}
        if woke:
            problems.append(f"{who} woke with nothing to do: {woke}")
    if problems:
        # What the hosts' collaboration shovels did while they woke: the arms of the loop that
        # took the rounds, so a wake with nothing to do names its source.
        shovels = log_lines(session, "the shovel's rounds")[-6:]
        raise Failed(f"{'; '.join(problems)} ({json.dumps(out)})\n  the shovels' rounds: "
                     f"{shovels}")
    return out


ANSI = re.compile(r"\x1b\[[0-9;]*m")


def bound_windows(session: Session) -> dict[str, list[int]]:
    """The processes the session bound to each app's window, by the app: a spare window process
    names no app of its own, so the session's word is what says whose windows it shows."""
    out: dict[str, list[int]] = {}
    for line in log_lines(session, "a window was bound to the app"):
        if "app" in line and "pid" in line:
            out.setdefault(line["app"].strip('"'), []).append(int(line["pid"]))
    return out


def window_processes(bound: dict[str, list[int]], app: str) -> list[int]:
    """The tilolang window processes behind the processes the session bound to `app`: the session
    starts each window as the launcher in the app's own sandbox, and the launcher starts the
    app's process below it."""
    out: list[int] = []
    for started in bound.get(app, []):
        for pid in [started, *descendants(started)]:
            if pid not in out and exe(pid).endswith("/bin/tilolang-process"):
                out.append(pid)
    return out


def log_lines(session: Session, pattern: str) -> list[dict]:
    """The session log's tracing lines matching `pattern`, each as its `key=value` fields."""
    out = []
    for line in ANSI.sub("", session.log()).splitlines():
        if re.search(pattern, line):
            out.append(dict(re.findall(r"(\w+)=(\S+)", line)))
    return out


def check_hosted_here(session: Session, windows: dict, out: Path) -> dict:
    """The session's own workspace is hosted by this device: this device holds it (the shell's
    dump names it among the workspaces kept here, not as a replica still on its way from
    another device), so its apps wait on no host and each shows its own state at once."""
    state = session.state_dump()
    held = {row["workspace"] for row in state.get("held_workspaces") or []}
    # A workspace's name is its governance's, projected by the device showing it, so the layout's
    # rows name none: a row waits on its id.
    waiting = [w.get("name") or w["id"] for w in state["workspace_tree"]["workspaces"]
               if w["id"] not in held]
    if waiting:
        raise Failed(f"the session's own workspace is held by another device, so its apps wait "
                     f"on that host: {waiting}")
    return {"held_workspaces": state["held_workspaces"],
            "snapshots": snapshots(session, windows, out, "first-")}


def probe_packages(state: Path, out: Path) -> list[Path]:
    """The probe as Today (whose surface declares that it reads Notes' kinds)
    and as Chat (which declares no read): each package is the app's own, with
    the probe as its entrypoint and the routes to try in its payload. Bakes the
    probe's runtime bundle into the session, signed by its runtime publisher."""
    probe = Path(os.environ.get("TILO_COLLAB_PROBE") or TARGET / "debug/tilo-collab-probe")
    if not probe.is_file():
        raise Failed(f"no probe at {probe} (cargo build -p collab-probe)")
    bundle = state / "apps/runtimes" / PROBE_RUNTIME
    shutil.rmtree(bundle, ignore_errors=True)
    run([BIN / "tilo-runtime-bundle", "build", "--version", PROBE_RUNTIME, "--out", bundle,
         "--include-bin", probe, "--identity", state / "keys/publisher.json"])
    identity = Path(os.environ.get("XDG_STATE_HOME", Path.home() / ".local/state")) / "tilolang/publisher.json"
    tapps = []
    for name, routes in PROBE_ROUTES.items():
        staged = out / f"probe-{name}"
        shutil.rmtree(staged, ignore_errors=True)
        shutil.copytree(out / "build" / name / "payload", staged / "payload")
        # A package that carries a tilolang module runs its instance in a tilolang host, whatever
        # its entrypoint says; the probe is a program of its own, so the payload is the app's
        # surface and data alone, and the device starts the entrypoint the package names.
        (staged / "payload/app.wasm").unlink(missing_ok=True)
        (staged / "payload/probe-routes").write_text("\n".join(routes) + "\n")
        manifest = (out / "build" / name / "manifest.toml").read_text()
        # The probe runs as an app launched with that app's own ownership, as any app's process
        # is: its entrypoint names the probe's runtime, not tilolang's, so the session starts it
        # as an app process rather than handing a tilolang host its instance.
        manifest, n = re.subn(r'(?m)^optional-runtimes = \["([^"]*)"\]',
                              f'optional-runtimes = ["\\1", "probe/{PROBE_RUNTIME}"]', manifest)
        manifest, m = re.subn(r'(?ms)^\[entrypoint\]\nruntime = "[^"]*"\nbin = "[^"]*"',
                              f'[entrypoint]\nruntime = "probe/{PROBE_RUNTIME}"\nbin = "bin/tilo-collab-probe"',
                              manifest)
        if n != 1 or m != 1:
            raise Failed(f"cannot point {name}'s manifest at the probe")
        (staged / "manifest.toml").write_text(manifest)
        tapp = staged / f"{name}.tapp"
        run([BIN / "tilo-app-package", "pack", "--manifest", staged / "manifest.toml",
             "--payload", staged / "payload", "--identity", identity, "--output", tapp])
        tapps.append(tapp)
    return tapps


def open_probes(session: Session) -> None:
    """The probe packages up, each with a window: one the shell already shows is left to it (a
    workspace's record says what was open in it), the rest opened as a person opens an app."""
    for name in PROBE_ROUTES:
        session.launch(app_id(name))


def check_routes(session: Session) -> dict:
    """Launch the probe as Today and as Tasks and read what the broker let
    each do on the routes it tried. Each probe says on its own output which of its routes it
    joined, and the device writes what an app says into the session's log as it comes, so the
    lines are read wherever they stand. Both probes try Notes' route, and only the app that
    declares reading its kinds can join it: the joined answer is Today's and the refused one is
    Chat's."""
    open_probes(session)
    answer = re.compile(r"probe: ROUTE (\S+) (.*)")
    launched = re.compile(r'probe: launched as "(.*?)"')
    notes, chat, today = app_id("notes"), app_id("chat"), app_id("today")
    def answered():
        log = session.log()
        by_route: dict[str, list[str]] = {}
        for route, said in answer.findall(log):
            by_route.setdefault(route, []).append(said)
        joined = next((said for said in by_route.get(notes, []) if said.startswith("JOINED")), None)
        refused = next((said for said in by_route.get(notes, [])
                        if said.startswith("JOIN-REFUSED")), None)
        own = (by_route.get(today) or [None])[0]
        started = set(launched.findall(log))
        if joined and refused and own is not None and {today, chat} <= started:
            return joined, refused, own
        return None
    try:
        joined, refused, own = until("the probes' route answers", answered, 60)
    except Failed:
        log = session.log().splitlines()
        said = [line for line in log if "probe:" in line][-8:]
        launched = [line for line in log
                    if any(word in line for word in ("could not start", "app host",
                                                     "application launch requested",
                                                     "the app host", "launch failed"))][-8:]
        raise Failed(f"the probes' route answers: {said} launches {launched}") from None
    if not ("WRITE-REFUSED" in joined
            and ("may not change" in joined or "not allowed to change" in joined)):
        raise Failed(f"Today's declared read of Notes was not a read-only join: {joined!r}")
    return {f"{today} -> {notes}": joined, f"{chat} -> {notes}": refused,
            f"{today} -> {today}": own}


def run_checks(summary: dict, checks) -> bool:
    for name, check in checks:
        print(f"==> {name}", file=sys.stderr)
        try:
            summary["checks"][name] = check()
            print(json.dumps({name: summary["checks"][name]}, indent=2))
        except Failed as error:
            summary["failed"].append(name)
            summary["checks"][name] = {"failed": str(error)}
            print(f"FAIL {name}: {error}", file=sys.stderr)
            if name in ("launch", "processes"):
                return False
    return True


def apps_phases(summary: dict, session: Session, out: Path) -> bool:
    """The apps in a session of their own, then the route checks in a second start of it."""
    state = session.state
    apps = [out / "build" / f"{n}.tapp" for n in APPS]
    session.start(out=out, tag="apps", tapps=apps, apps="", env={"RUST_LOG": SESSION_LOG})
    pid = session.proc.pid
    # Today's window before Tasks holds a task, which its card is held to after.
    today_before: list[bytes] = []
    ok = run_checks(summary, [
        ("registry", lambda: check_registry(session)),
        ("launch", lambda: launch_all(session)),
        ("processes", lambda: check_processes(session, pid)),
        ("hosts", lambda: check_hosts(session, summary["checks"]["processes"], pid)),
        # Before anything is in them: the session's own workspace is this device's to
        # host, so no app waits on a host and each shows its own state.
        ("hosted-here", lambda: check_hosted_here(session, summary["checks"]["launch"], out)),
        ("actions", lambda: check_actions(session)),
        ("history", lambda: check_history(session)),
        ("snapshots", lambda: snapshots(session, summary["checks"]["launch"], out)),
        ("activation", lambda: check_activation(session)),
        ("read", lambda: check_read(session)),
        # Before the checks that type into the shell: every app's threads are held to sleeping
        # on a shell no other check has just touched.
        ("idle", lambda: check_idle(session, summary["checks"]["processes"], pid)),
        ("today-before", lambda: hold_today(session, out, today_before)),
        ("windows", lambda: check_windows(session, summary["checks"]["processes"], pid, out)),
        ("titles", lambda: check_titles(session, out)),
        ("today", lambda: check_today(session, out, today_before[0])),
        ("kept", lambda: keep_task(session)),
        # After a task was typed into a window, as a person opens tasks after typing one.
        ("record-open", lambda: check_record_open(session, out)),
        ("places", lambda: check_places(session, out)),
    ])
    session.stop()
    # The next start writes its own session log over this one.
    shutil.copy(state / "logs/session.log", out / "shell-apps.log")
    if not ok:
        return False
    if "kept" not in summary["failed"]:
        # The same session started again, with what Tasks held when it stopped, and Today opened.
        session.start(out=out, tag="reopened", tapps=apps, apps="",
                      env={"RUST_LOG": SESSION_LOG})
        run_checks(summary, [("reopened", lambda: check_reopened(session, out))])
        session.stop()
        shutil.copy(state / "logs/session.log", out / "shell-reopened.log")
    # Route access, with the probe installed as Today and as Tasks. The probes first: until
    # a package names the probe's runtime, the collection after each install reclaims it.
    tapps = [*probe_packages(state, out), out / "build/notes.tapp"]
    # Only the packages this check is about: the probe as Today and Tasks, and Notes.
    session.start(out=out, tag="routes", tapps=tapps, apps="",
                  env={"RUST_LOG": SESSION_LOG})
    run_checks(summary, [("routes", lambda: check_routes(session))])
    session.stop()
    shutil.copy(state / "logs/session.log", out / "shell-routes.log")
    return True


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--no-build", action="store_true")
    parser.add_argument("--out", type=Path, default=TARGET / "tilolang-e2e")
    parser.add_argument("--keep", action="store_true")
    args = parser.parse_args()
    out = args.out.resolve()
    shutil.rmtree(out, ignore_errors=True)
    out.mkdir(parents=True)
    state = out / "state"
    tool = BIN / "tilolang"
    os.environ.setdefault("TMPDIR", str(Path.home() / "tmp"))
    Path(os.environ["TMPDIR"]).mkdir(parents=True, exist_ok=True)

    print("==> preparing the session", file=sys.stderr)
    prepare(state, apps="", built=not args.no_build,
            remote=os.environ.get("TILO_NESTED_SESSION_BUILD_EXEC"))
    if not args.no_build:
        print("==> building the probe", file=sys.stderr)
        run(["cargo", "build", "-p", "collab-probe", "--bin", "tilo-collab-probe"], cwd=REPO)
    runtime = (state / "apps/runtimes/.version").read_text().strip()
    print("==> tilolang build", file=sys.stderr)
    run([tool, "build", "--locked", REPO / "apps/tl/today", "--search", REPO / "apps/tl",
         "--out", out / "build", "--tilo-runtime", f"tilo-runtime/{runtime}"])

    summary: dict = {"checks": {}, "failed": []}
    # The session running now, stopped at the end whatever happens.
    session = Session(state)
    try:
        apps_phases(summary, session, out)
    except Failed as error:
        summary["failed"].append("session")
        summary["error"] = str(error)
        print(f"FAIL {error}", file=sys.stderr)
    finally:
        if not args.keep:
            session.stop()
        (out / "summary.json").write_text(json.dumps(summary, indent=2))
    print(f"==> {'FAILED: ' + ', '.join(summary['failed']) if summary['failed'] else 'every check passed'}"
          f" (summary: {out / 'summary.json'})", file=sys.stderr)
    return 1 if summary["failed"] else 0


if __name__ == "__main__":
    sys.exit(main())
