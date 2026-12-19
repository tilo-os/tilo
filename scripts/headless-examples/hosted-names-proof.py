#!/usr/bin/env python3
"""Two people in one workspace read each other by name in a tilolang app.

Ada's session hosts the workspace and Bo's joins it ([`two_people.joined`]); both open the
tilolang Chat this tree builds, installed as a signed package. Ada makes a channel and writes in
it. Bo's window, read as a screen reader reads it (AT-SPI, on his session's own bus), says
"Ada is typing…" while she types, names her as the author of what she sent ("Ada", never
"Unknown member"), and says no one is typing once she sent. Ada's own window names her
as the author too, never as a guest.

    python3 scripts/headless-examples/hosted-names-proof.py --out DIR [--build]

Each step's AT-SPI names and both shells are written to DIR on the way; a step that fails
leaves both shells as they stood (host-failed.png, peer-failed.png).
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from real_apps import BUILD, REPO, Failed, Session, build, run, until, window_workspace  # noqa: E402
from two_people import joined  # noqa: E402

sys.path.insert(0, str(REPO / "tools"))
from atspi_external_client import (  # noqa: E402
    APP_TREE_NODE_LIMIT, PATH_RE, AtspiClient, CheckError, bus_pids, command,
)

# Use the same compositor-checked physical press as the app walks.
_spec = importlib.util.spec_from_file_location("app_walk", Path(__file__).with_name("app-walk.py"))
walk = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(walk)

CHAT = "so.tilo.chat"
OPENING = {"Everyone", "No channels yet", "New channel"}
# The AT-SPI role a window answers with (AtspiRole::Frame, which AccessKit's Role::Window is).
ROLE_FRAME = 23
CHANNEL = "new-channel"
MESSAGE = "hello Bo"
TYPING = "Ada is typing…"
UNNAMED = "Unknown member"
GUEST = "Guest"


def chat_tapp(out: Path):
    """What both sessions install: Chat built against the runtime the host's state holds."""

    def built(state: Path) -> list[Path]:
        runtime = (state / "apps/runtimes/.version").read_text().strip()
        tilolang = next(p for p in (state / "bin/tilolang", BUILD / "bin/tilolang") if p.exists())
        run([tilolang, "build", "--locked", REPO / "apps/tl/chat", "--search", REPO / "apps/tl",
             "--out", out, "--tilo-runtime", f"tilo-runtime/{runtime}"])
        return [out / "chat.tapp"]

    return built


def session_bus(session: Session) -> str:
    """The private D-Bus session bus `session` runs on (dist/dev/session-bus.sh)."""
    buses = sorted(Path(session.runtime_directory()).glob("session-bus.*/bus"))
    if len(buses) != 1:
        raise Failed(f"{session.tag} runs on {len(buses)} session buses, not one")
    return f"unix:path={buses[0]}"


def accessibility_bus(session: Session) -> str:
    """Turn assistive technology on for `session`, as starting a screen reader does, and answer
    the AT-SPI bus its windows export their trees on."""
    bus = session_bus(session)
    command("gdbus", "call", "--address", bus, "--dest", "org.a11y.Bus",
            "--object-path", "/org/a11y/bus", "--method", "org.freedesktop.DBus.Properties.Set",
            "org.a11y.Status", "IsEnabled", "<true>")
    reply = command("gdbus", "call", "--address", bus, "--dest", "org.a11y.Bus",
                    "--object-path", "/org/a11y/bus", "--method", "org.a11y.Bus.GetAddress")
    match = re.search(r"'([^']+)'", reply)
    if not match:
        raise Failed(f"{session.tag}'s session has no AT-SPI bus: {reply.strip()}")
    return match.group(1)


def window_tree(client: AtspiClient, window: str,
                limit: int = APP_TREE_NODE_LIMIT) -> dict[str, str]:
    """The tree `window` draws, walked from its own node down: what it shows, never the desktop
    its window stands on."""
    pending, seen, result = [window], set(), {}
    while pending and len(seen) < limit:
        path = pending.pop(0)
        if path in seen:
            continue
        seen.add(path)
        result[path] = client.property(path, "Name")
        children = client.call(path, "org.a11y.atspi.Accessible.GetChildren")
        for child in PATH_RE.findall(children):
            if child not in seen:
                pending.append(child)
    return result


def chat_says(session: Session, address: str, seen: dict) -> list[str]:
    """Every name Chat's windows on the AT-SPI bus `address` export, as a screen reader reads
    them: one list for all of them, each window walked from its own node. `seen` gets each
    window's names. The session exports every window on its one connection, so a window is
    found by the app it draws and its frame's role, never by the process the export runs in:
    Chat's windows are the frames (role 23) named after the titles the session gives them."""
    # A window's frame names the page it shows; the shell names its tab after the page and the
    # app too ("Channels — Chat"), so either form finds it.
    titles = set()
    for window in session.windows():
        if window.get("app_id") != CHAT or not window.get("title"):
            continue
        titles.add(window["title"])
        titles.add(window["title"].rsplit(" — ", 1)[0])
    said: list[str] = []
    seen.clear()
    for name, pid in bus_pids(address).items():
        client = AtspiClient(address, name)
        try:
            whole = client.tree(APP_TREE_NODE_LIMIT)
        except CheckError:
            # Not an exporting application, or a subtree replaced while it was walked: the next
            # read walks it again.
            continue
        windows = [path for path, value in whole.items()
                   if client.role(path) == ROLE_FRAME
                   and (match := re.search(r"'((?:[^'\\]|\\.)*)'", value))
                   and match.group(1) in titles]
        names: list[str] = []
        for window in windows:
            try:
                tree = window_tree(client, window)
            except CheckError:
                continue
            for value in tree.values():
                match = re.search(r"'((?:[^'\\]|\\.)*)'", value)
                if match and match.group(1).strip():
                    names.append(match.group(1))
        if windows:
            seen[f"{name} {pid}"] = names
            said += names
    return said


def targets_of(session: Session) -> list[str]:
    """The names of the controls `session`'s shell shows."""
    return [target["name"] for target in session.targets()]


def shown_on(session: Session) -> list:
    """The controls `session`'s shell shows where it draws them, less the shell's own layers:
    what a failed step says the person was looking at."""
    return [(t["name"], t["rect"]) for t in session.targets()
            if not t["name"].startswith(("BackgroundLayer", "DesktopChrome"))]


def click_on(session: Session, name: str) -> None:
    """Click where `session`'s shell draws the control `name`, as a person points at it: the one
    window that shows it, whichever other windows are on the shell."""
    try:
        target = until(f"{name!r} on {session.tag}'s shell", lambda: next(
            (t for t in session.targets() if t["name"] == name), None), 60)
    except Failed as error:
        raise Failed(f"{error}; it shows {shown_on(session)}") from None
    x, y, width, height = target["rect"]
    session.click_at(x + width / 2, y + height / 2)


def opening(session, workspace):
    """One focused Chat client showing the membership entry and the empty channel list."""
    windows = session.windows(CHAT)
    if len(windows) != 1 or not windows[0].get("active"):
        return None
    window = windows[0]
    surface = window.get("surface") or {}
    if (surface.get("mapped") is not True or not surface.get("geometry")
            or surface.get("covered_by") or surface.get("clip") is not None):
        return None
    if window_workspace(session, window) != workspace:
        raise Failed("Chat is not in the joined workspace")
    area = surface["geometry"]
    offered, guard = walk.client_targets(session, dict(window, workspace_id=workspace))
    visible = [t for t in offered if walk.intersection(area, t.get("rect"), t["shown"])]
    if not OPENING.issubset(t["name"] for t in visible):
        return None
    buttons = [t for t in visible if t["name"] == "New channel" and t["pressable"]]
    if len(buttons) != 1:
        return None
    button = buttons[0]
    identity = button.get("identity") or ""
    if not identity.startswith(f"tl:{CHAT}:") or not identity.endswith("\x1fnew_channel"):
        return None
    x, y, w, h = walk.intersection(area, button["rect"], button["shown"])
    point = (x + w / 2, y + h / 2)
    guard["target"] = walk.clear_client_point(window, offered, point, button)
    return guard, point


def start_channel(ada, bo, workspace):
    """Never use an earlier screen reader observation as permission to click."""
    def ready():
        host = opening(ada, workspace)
        peer = opening(bo, workspace)
        return (host, peer) if host and peer else None

    host, peer = until("both shared Chat windows to show the empty channel list", ready)
    if opening(bo, workspace) != peer or opening(ada, workspace) != host:
        raise Failed("Chat changed before creating the first channel")
    if walk.click_client(ada, *host) != {"ok": {}}:
        raise Failed("the session did not acknowledge the New channel press")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--build", action="store_true", help="build the nested session first")
    args = parser.parse_args()
    out = args.out.resolve()
    if args.build:
        build(apps="")
    with joined(out, apps="", new_workspace=True, tapps=chat_tapp(out / "tapps"),
            names=("Ada", "Bo")) as (
            ada, bo, workspace, _link):
        reads, her_reads = accessibility_bus(bo), accessibility_bus(ada)
        last: dict[str, list[str]] = {}

        def bo_reads(step: str, wanted, deadline: float = 60.0) -> list[str]:
            """What Bo's window says once `wanted` holds of it, written down as `step`."""
            def read():
                said = chat_says(bo, reads, last)
                return said if wanted(said) else None
            try:
                return until(f"Bo's window to read {step}", read, deadline, 0.1)
            except Failed as error:
                # What the window named, so a step that failed says what it drew, and what the
                # session said of the workspace's members the window reads.
                named = [name for names in last.values() for name in names]
                said = [line for line in bo.log().splitlines()
                        if "members" in line or "a host serves" in line][-8:]
                raise Failed(f"{error}; Bo's window names {named}; the session said {said}") \
                    from None
            finally:
                (out / f"bo-{step}.json").write_text(json.dumps(last, indent=1))
                bo.snapshot(out / f"bo-{step}.png")
                ada.snapshot(out / f"ada-{step}.png")

        ada.launch(CHAT)
        bo.launch(CHAT)
        # Everyone comes from the membership list. A fresh workspace has no channels
        # yet, so the empty state belongs beside it until Ada creates the first one.
        bo_reads("opened", OPENING.issubset)
        # Ada makes a channel and stands in it; Bo opens it once it reached him.
        start_channel(ada, bo, workspace)
        until("Ada's channel open in her window",
              lambda: f"Message #{CHANNEL}" in targets_of(ada), 60)
        until("Ada's channel listed in Bo's window", lambda: CHANNEL in targets_of(bo), 120)
        click_on(bo, CHANNEL)
        try:
            until("the channel open in Bo's window",
                  lambda: f"Message #{CHANNEL}" in targets_of(bo), 60)
        except Failed as error:
            raise Failed(f"{error}; Bo's windows are {bo.windows()} and his shell shows "
                         f"{shown_on(bo)}") from None
        # Ada types, and Bo reads that she is typing, by her name.
        click_on(ada, f"Message #{CHANNEL}")
        ada.type(MESSAGE)
        typing = bo_reads("typing", lambda said: TYPING in said)
        # She sends: Bo reads what she said under her name (one "Ada" more than the sidebar's
        # conversation with her), and no one typing any more.
        click_on(ada, "Send")
        said = bo_reads("sent", lambda said: MESSAGE in said and TYPING not in said)
        if UNNAMED in said or said.count("Ada") <= typing.count("Ada"):
            raise Failed(f"Bo's window does not name Ada as the author: {said}")
        # Her own window names her too, by the name she gave, never as a guest.
        hers = until("Ada's window to name her as the author",
                     lambda: (mine if MESSAGE in (mine := chat_says(ada, her_reads, {}))
                              and "Ada" in mine else None), 60, 0.1)
        if GUEST in hers or UNNAMED in hers:
            raise Failed(f"Ada's window does not name her: {hers}")
        print(json.dumps({"bo_reads": said}, indent=1))
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Failed as error:
        print(f"FAILED: {error}", file=sys.stderr)
        sys.exit(1)
