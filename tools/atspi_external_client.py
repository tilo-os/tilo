#!/usr/bin/env python3
"""Exercise packaged Tilo apps through the real AT-SPI D-Bus endpoint.

This is deliberately an *external* client: it asks the running Tilo session
to open an installed app the way a screen-reader user does (the compositor's
launcher, over AT-SPI), finds the app's window on the accessibility bus,
walks exported objects, and invokes an action using the
public AT-SPI interfaces.  The app therefore starts exactly as a user's would:
through the launcher, inside its sandbox, attached to the session's runtime
host.  The client does not import the UI crate or inspect an in-process
AccessKit tree.

A Tilo app's window is a window of the session's own AT-SPI application: its
process sent the session the tree assistive technology reads over its
shell-ui connection, and the session publishes it.  ``open APP_NAME``
therefore prints ``BUS@PATH PID``: the session's bus, the window's object path
in it, and the pid of the process that drew the window. A program that is not
a Tilo app still joins the bus as an application of its own, and ``BUS`` alone
names its root. ``names BUS`` prints every accessible name in the window,
``type BUS TEXT`` sets its first editable text field, and ``click BUS NAME``
invokes the click action of the node named NAME once it appears.

``page`` opens Browser the same way and serves a page from this machine. Once
the address field holds keyboard focus it prints ``ready URL``; the caller
types that address on the real keyboard. The check passes when Browser's engine fetched
the page and Browser names the loaded document after its title.

``scenario APP_ID`` runs one installed package's certified accessibility
scenario by its package id. With ``--include-others``, the named app is required
and runs first. Add ``--settings-network`` to check the network in that run's
Settings window. With no command, every installed scenario runs.

``settings-network`` opens Settings' Network pane and requires what it reads
out to match ``nmcli`` on the same device: the connected Wi-Fi network, the
wired link, NetworkManager's connectivity verdict, and no read error.

``new-tab APP_NAME`` proves tabs are the desktop's: it opens the app, prints
``READY``, and waits for the person (the check's real keyboard) to press
Super+T. The app must answer with another window of itself, in a new desktop
tab beside the first. The shell exposes both windows and a single tab strip.

``osk-search FIFO`` proves the on-screen keyboard on a touchscreen: it opens
the app palette, taps its search field through the root touchscreen helper
serving FIFO (``input-hotplug-check.sh touchscreen``), requires the keyboard
service to start and stay running, taps three of its letter keys and reads the
typed letters back from the field.

The small ``[accessibility.atspi_acceptance]`` section in a signed app
manifest is the certification data.  Adding an app is data, not another
one-off screen-reader script.  Scenarios are intentionally limited to a safe
navigation/action and a visible post-action name; hardware, credentials, and
network journeys remain product-specific acceptance work.
"""

from __future__ import annotations

import argparse
from collections import deque
from collections.abc import Iterator
from contextlib import contextmanager, nullcontext
import html
import http.server
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import sys
import threading
import time
import tomllib
from dataclasses import dataclass


ROOT_PATH = "/org/a11y/atspi/accessible/root"
# AccessKit exports /org/a11y/...; GTK namespaces UUID keys under its app id.
# Parse the quoted D-Bus object paths, without assuming a provider's prefix.
PATH_RE = re.compile(r"'(/[A-Za-z0-9_/]+)'")
POLL_SECONDS = 0.05
START_TIMEOUT_SECONDS = 20
# A window exposes its published actions alongside the rendered controls.
# Files alone can list over 128 nodes before reaching its sidebar.
APP_TREE_NODE_LIMIT = 2048
SHELL_TREE_NODE_LIMIT = 1024
# The session's compositor owns this backend name; it identifies the shell's
# AT-SPI connection without reading another process's /proc entry.
SHELL_BUS_NAME = "org.freedesktop.impl.portal.desktop.tilo"
# The dock launcher is available even with windows open. The workspace
# card named "Open an app" only exists on an empty desktop.
OPEN_APP_ACTION = "Launcher"
APP_QUERY = "Search apps, windows, actions and files"
# AT-SPI role numbers (AtspiRole) the check tells apart.
ROLE_PAGE_TAB = 37
ROLE_PAGE_TAB_LIST = 38
ROLE_TREE_ITEM = 91
# Document frame, spreadsheet, presentation, text, web and email.
DOCUMENT_ROLES = frozenset({82, 92, 93, 94, 95, 96})
LAUNCH_TIMEOUT_SECONDS = 120
PAGE_TITLE = "Tilo browser engine check"
# Typing the address and starting the engine, under emulation on some jobs.
PAGE_TIMEOUT_SECONDS = 300


class CheckError(RuntimeError):
    """A release-check failure with enough context for a maintainer to act."""


@dataclass(frozen=True)
class Scenario:
    app_id: str
    app_name: str
    binary: str
    root: str
    required: tuple[str, ...]
    action: str
    after_action: tuple[str, ...]
    # The runtime bundle the entrypoint's binary is in, as `<name>/<version>`;
    # empty when the binary is in the package's own payload.
    runtime: str = ""


def command(*args: str, check: bool = True) -> str:
    completed = subprocess.run(args, text=True, capture_output=True, check=False)
    if check and completed.returncode:
        detail = completed.stderr.strip() or completed.stdout.strip()
        raise CheckError(f"{' '.join(args[:5])} failed: {detail}")
    return completed.stdout


def atspi_address() -> str:
    output = command(
        "gdbus", "call", "--session", "--dest", "org.a11y.Bus",
        "--object-path", "/org/a11y/bus", "--method", "org.a11y.Bus.GetAddress",
    )
    match = re.search(r"'([^']+)'", output)
    if not match:
        raise CheckError(f"org.a11y.Bus returned no AT-SPI address: {output.strip()}")
    return match.group(1)


def scenario_from_manifest(path: Path) -> Scenario | None:
    with path.open("rb") as source:
        document = tomllib.load(source)
    accessibility = document.get("accessibility", {})
    spec = accessibility.get("atspi_acceptance") if isinstance(accessibility, dict) else None
    if not isinstance(spec, dict):
        return None
    package = document.get("package", {})
    entrypoint = document.get("entrypoint", {})
    values = {
        "app_id": package.get("id"),
        "app_name": package.get("name"),
        "binary": entrypoint.get("bin"),
        "root": spec.get("root"),
        "action": spec.get("action"),
    }
    required = spec.get("required", [])
    after_action = spec.get("after_action", [])
    if not all(isinstance(value, str) and value for value in values.values()):
        raise CheckError(f"{path}: incomplete [accessibility.atspi_acceptance] data")
    if not isinstance(required, list) or not isinstance(after_action, list):
        raise CheckError(f"{path}: required and after_action must be string arrays")
    if not all(isinstance(value, str) and value for value in required + after_action):
        raise CheckError(f"{path}: required and after_action must be string arrays")
    if not required or not after_action:
        raise CheckError(f"{path}: require non-empty required and after_action evidence")
    return Scenario(
        app_id=values["app_id"], app_name=values["app_name"], binary=values["binary"],
        root=values["root"], required=tuple(required), action=values["action"],
        after_action=tuple(after_action),
        runtime=entrypoint.get("runtime", ""),
    )


def is_tilolang(runtime: str) -> bool:
    """Whether an entrypoint's runtime is a tilolang one (`tilolang/<version>`),
    whose bundle holds the binary that runs a package."""
    name, separator, version = runtime.partition("/")
    return name == "tilolang" and bool(separator) and bool(version)


def installed_scenarios(
    payload_root: Path, runtime_root: Path = Path("/usr/lib/tilo-runtime")
) -> list[tuple[Scenario, Path]]:
    scenarios: list[tuple[Scenario, Path]] = []
    for manifest in sorted(payload_root.glob("*/manifest.toml")):
        scenario = scenario_from_manifest(manifest)
        if scenario:
            # package-store keeps signed metadata in <hash>.pkg and the
            # materialised executable tree beside it in <hash>; the image's
            # store names the tree by the payload root hash the signed root
            # commits to (bytes 44..76), under trees/ beside pkgs/.
            payload = manifest.parent
            if payload.name.endswith(".pkg"):
                if not re.fullmatch(r"[0-9a-f]{64}\.pkg", payload.name):
                    raise CheckError(f"invalid installed package metadata directory: {payload}")
                tree = payload.with_name(payload.name[:-4])
                signed = payload / "signed-root"
                if not tree.is_dir() and signed.is_file():
                    tree = payload.parent.parent / "trees" / signed.read_bytes()[44:76].hex()
                payload = tree
            # A tilolang package's payload is its module; the program that
            # runs it is the runtime bundle's binary, which its entrypoint
            # names beside the payload. The launcher finds a bundle by its
            # version alone, under the runtime root.
            if is_tilolang(scenario.runtime):
                version = scenario.runtime.split("/", 1)[1]
                binary = runtime_root / version / scenario.binary
            else:
                binary = payload / scenario.binary
            if not binary.is_file() or not os.access(binary, os.X_OK):
                raise CheckError(f"{scenario.app_id}: certified binary is absent: {binary}")
            scenarios.append((scenario, binary))
    if not scenarios:
        raise CheckError(
            f"no [accessibility.atspi_acceptance] scenarios under {payload_root}; "
            "the installed image lost its core-app certification data"
        )
    return scenarios


class AtspiClient:
    def __init__(self, address: str, bus_name: str):
        self.address = address
        # A window the session exports is a window of the session's own
        # application now: ``bus@path`` names one window of it, and a plain bus
        # name reads the application's root, as an app's own connection does.
        if "@" in bus_name:
            self.bus_name, self.root = bus_name.split("@", 1)
        else:
            self.bus_name, self.root = bus_name, ROOT_PATH

    def call(self, path: str, interface_method: str, *args: str, check: bool = True) -> str:
        return command(
            "gdbus", "call", "--address", self.address, "--dest", self.bus_name,
            "--object-path", path, "--method", interface_method, *args, check=check,
        )

    def role(self, path: str) -> int | None:
        """The node's AT-SPI role number (AtspiRole). AccessKit answers
        Accessible.GetRole but has no role-name method, so roles are compared
        by number."""
        reply = self.call(path, "org.a11y.atspi.Accessible.GetRole", check=False)
        match = re.search(r"uint32\s+(\d+)", reply)
        return int(match.group(1)) if match else None

    def property(self, path: str, name: str) -> str:
        return self.call(
            path, "org.freedesktop.DBus.Properties.Get", "org.a11y.atspi.Accessible", name,
        )

    def tree(self, limit: int = APP_TREE_NODE_LIMIT) -> dict[str, str]:
        return dict(self.nodes(limit))

    def nodes(
        self, limit: int, *, live: bool = False,
    ) -> Iterator[tuple[str, str]]:
        """Walk breadth first. Only a live lookup can skip a vanished subtree."""
        pending = deque([self.root])
        seen: set[str] = set()
        while pending and len(seen) < limit:
            path = pending.popleft()
            if path in seen:
                continue
            seen.add(path)
            try:
                yield path, self.property(path, "Name")
                children = self.call(path, "org.a11y.atspi.Accessible.GetChildren")
            except CheckError as error:
                if live and "org.freedesktop.DBus.Error.UnknownObject" in str(error):
                    continue
                raise
            pending.extend(PATH_RE.findall(children))

    @staticmethod
    def named(tree: dict[str, str], expected: str) -> list[str]:
        needle = f"'{expected}'"
        return [path for path, name in tree.items() if needle in name]

    def interfaces(self, path: str) -> str:
        return self.call(path, "org.a11y.atspi.Accessible.GetInterfaces", check=False)

    def set_text(self, path: str, value: str) -> bool:
        result = self.call(path, "org.a11y.atspi.EditableText.SetTextContents", value, check=False)
        return "true" in result

    def clickable(self, tree: dict[str, str], expected: str) -> list[str]:
        """Paths of the nodes named EXPECTED that offer AT-SPI's click action."""
        return [path for path in self.named(tree, expected) if self.offers_click(path)]

    def offers_click(self, path: str) -> bool:
        return "'click'" in self.call(path, "org.a11y.atspi.Action.GetActions", check=False)

    def focused(self, path: str) -> bool:
        reply = self.call(path, "org.a11y.atspi.Accessible.GetState", check=False)
        word = re.search(r"uint32\s+(\d+)", reply)
        return bool(word and int(word.group(1)) & FOCUSED_STATE_BIT)

    def has_bounds(self, path: str) -> bool:
        rect = extents_reply(
            self.call(path, "org.a11y.atspi.Component.GetExtents", SCREEN_COORDS, check=False)
        )
        return rect is not None and rect[2] > 0 and rect[3] > 0

    def click(self, tree: dict[str, str], expected: str, *, rendered: bool = False) -> None:
        self.activate(self.clickable(tree, expected), expected, rendered=rendered)

    def activate(self, paths: list[str], expected: str, *, rendered: bool) -> None:
        if not paths:
            raise CheckError(f"AT-SPI tree has no click-capable node named {expected!r}")
        if rendered:
            paths = [path for path in paths if self.has_bounds(path)]
            if not paths:
                raise CheckError(f"no clickable {expected!r} control has visible bounds")
        path = paths[0]
        if len(paths) > 1:
            # A sidebar destination and its published command can share a
            # name. The command can open a permission prompt instead of
            # navigating, so prefer a unique sidebar item in either tree order.
            navigation = [item for item in paths if self.role(item) == ROLE_TREE_ITEM]
            if len(navigation) == 1:
                path = navigation[0]
        result = self.call(path, "org.a11y.atspi.Action.DoAction", "0")
        if "true" not in result:
            raise CheckError(f"AT-SPI action {expected!r} was rejected: {result.strip()}")


# Below its breakpoint an app built on the shared shell shows one screen at a
# time: it opens on the selected pane, with a Back arrow to its navigation list
# (crates/ui/ui-core/src/widget/app_shell.rs). A tiled desktop window is often
# that narrow. Someone who cannot see an entry there goes back to the list once.
NARROW_BACK = "Back"


def wait_for_reachable(
    client: AtspiClient,
    names: tuple[str, ...],
    subject: str,
    limit: int = APP_TREE_NODE_LIMIT,
    clickable: bool = False,
) -> dict[str, str]:
    """The app's tree once it exposes every name in NAMES (as something that
    can be clicked, with CLICKABLE), going back from a narrow window's pane to
    its list once if that is where they are."""
    find = client.clickable if clickable else client.named
    deadline = time.monotonic() + START_TIMEOUT_SECONDS
    latest: dict[str, str] = {}
    went_back = False
    while True:
        try:
            latest = client.tree(limit)
            if all(find(latest, name) for name in names):
                return latest
            if not went_back and client.clickable(latest, NARROW_BACK):
                client.click(latest, NARROW_BACK)
                went_back = True
                # The list replaces the pane; give the deadline back for it.
                deadline = time.monotonic() + START_TIMEOUT_SECONDS
        except CheckError:
            # AccessKit can replace a subtree while it is walked; walk again.
            pass
        if time.monotonic() >= deadline:
            break
        time.sleep(POLL_SECONDS * 4)
    # A Settings window can contain a one-use device code. Report only
    # the controls we requested, never the contents of the window.
    raise CheckError(
        f"{subject}: tree never exposed {'click-capable ' if clickable else ''}"
        f"{', '.join(names)}{' (also not after going Back)' if went_back else ''}"
    )


def bus_pids(address: str) -> dict[str, int]:
    """Unique AT-SPI connections and the process behind each."""
    result: dict[str, int] = {}
    for line in command("busctl", f"--address={address}", "list", "--no-pager", check=False).splitlines():
        fields = line.split()
        if len(fields) > 1 and fields[0].startswith(":") and fields[1].isdigit():
            result[fields[0]] = int(fields[1])
    return result


def shell_pid() -> int:
    """The compositor process: the owner of the portal backend's bus name."""
    output = command(
        "busctl", "--user", "call", "org.freedesktop.DBus", "/org/freedesktop/DBus",
        "org.freedesktop.DBus", "GetConnectionUnixProcessID", "s", SHELL_BUS_NAME,
    )
    return int(output.split()[-1])


def shell_client(address: str) -> AtspiClient:
    pid = shell_pid()
    deadline = time.monotonic() + START_TIMEOUT_SECONDS
    while time.monotonic() < deadline:
        for bus, owner in bus_pids(address).items():
            if owner == pid:
                return AtspiClient(address, bus)
        time.sleep(POLL_SECONDS)
    raise CheckError(f"the Tilo compositor (pid {pid}) is not on the AT-SPI bus")


def shell_tree(shell: AtspiClient) -> dict[str, str]:
    deadline = time.monotonic() + START_TIMEOUT_SECONDS
    while True:
        try:
            return shell.tree(SHELL_TREE_NODE_LIMIT)
        except CheckError:
            if time.monotonic() >= deadline:
                raise
            time.sleep(POLL_SECONDS)


def wait_for_shell_node(shell: AtspiClient, name: str) -> str:
    # The session includes every open app. A changing sibling window must
    # neither restart a launcher lookup nor delay using the control we found.
    deadline = time.monotonic() + LAUNCH_TIMEOUT_SECONDS
    while time.monotonic() < deadline:
        for path, label in shell.nodes(SHELL_TREE_NODE_LIMIT, live=True):
            if f"'{name}'" not in label:
                continue
            if shell.offers_click(path):
                return path
        time.sleep(POLL_SECONDS * 4)
    raise CheckError(f"the session exposed no actionable {name!r} over AT-SPI")


def app_behind(pid: int) -> int:
    """The app behind an AT-SPI connection. A sandboxed app reaches the bus
    through the launcher's filtered proxy, so the bus reports the proxy's pid;
    the app is the launcher's descendant that is neither a proxy nor bwrap."""
    def comm(process: int) -> str:
        try:
            return Path(f"/proc/{process}/comm").read_text().strip()
        except OSError:
            return ""

    if comm(pid) != "xdg-dbus-proxy":
        return pid
    try:
        launcher = int(Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[1])
    except (OSError, IndexError, ValueError):
        return pid
    children: dict[int, list[int]] = {}
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            parent = int((entry / "stat").read_text().rsplit(")", 1)[1].split()[1])
        except (OSError, IndexError, ValueError):
            continue
        children.setdefault(parent, []).append(int(entry.name))
    pending = list(children.get(launcher, []))
    while pending:
        process = pending.pop(0)
        if comm(process) not in ("xdg-dbus-proxy", "bwrap"):
            return process
        pending.extend(children.get(process, []))
    return pid


def process_command(pid: int) -> str:
    try:
        return Path(f"/proc/{pid}/cmdline").read_bytes().replace(b"\0", b" ").decode(errors="replace").strip()[:160]
    except OSError:
        return "(exited)"


def app_log(app_name: str) -> str:
    """Why a launch failed, for a failed open. The compositor records each
    launch and the app's own output in its session log, not the journal."""
    session_log = Path.home() / ".local/state/tilo/session-logs/latest.log"
    try:
        lines = session_log.read_text(errors="replace").splitlines()[-2000:]
    except OSError as error:
        return f"(no session log: {error})"
    needles = ("tilo::app_launch", "[app so.tilo.", app_name.lower())
    relevant = [line for line in lines if any(n in line.lower() for n in needles)]
    return " | ".join(line[:300] for line in relevant[-12:]) or "(nothing)"


def is_app_connection(client: AtspiClient) -> bool:
    """Whether a connection that appeared after the launch is an application:
    it exports an application node. Clients such as gdbus or busctl do not.
    The application node is named after the executable, not the display
    name, so the launch itself is what identifies the app."""
    try:
        name = client.property(ROOT_PATH, "Name")
    except CheckError:
        return False
    return re.search(r"'[^']+'", name) is not None


def open_in_session(
    address: str, app_name: str, *, action: str | None = None, package: str | None = None,
) -> tuple[str, int]:
    """Launch an app or its named action through the palette, or open a package directly.

    Return the window to drive and the app's pid: a ``bus@path`` window of the
    session's own AT-SPI application for a Tilo app, whose tree the session
    publishes, or the app's own bus for a program that is not one."""
    shell = shell_client(address)
    before_buses = set(bus_pids(address))
    before_pids = set(all_pids())
    if package:
        windows = session_windows(shell)
        # A running workspace can briefly omit an installed package while updating
        # its catalogue. Wait for the offer on one connection, never replay an open.
        command("tilo", "open", "--wait-for-app", str(START_TIMEOUT_SECONDS), package)
        return opened_window(address, shell, before_buses, before_pids, windows, app_name)
    label = action or app_name
    # The Apps and Actions sections can both publish "Notes". The first
    # answer can be either one, so disambiguate before the first query.
    query = action or package_id_for(app_name) or app_name
    field = open_search_field(shell)
    candidate = None
    deadline = time.monotonic() + LAUNCH_TIMEOUT_SECONDS
    while time.monotonic() < deadline:
        # The palette can replace its initial field after accepting a write.
        # Retry only a missing query, never the launch or another window's input.
        if read_text(shell, field) != query:
            candidate = None
            shell.set_text(field, query)
        time.sleep(POLL_SECONDS * 4)
        # Autocomplete publishes its suggestions under the editable field.
        # A shortcut behind the palette can have the same name and leave
        # the palette covering the window it opens.
        palette = AtspiClient(address, f"{shell.bus_name}@{field}")
        try:
            labels = app_labels(palette)
        except CheckError:
            candidate = None
            field = wait_for_search_field(shell)
            continue
        rows = [
            path for path, name in labels.items()
            if name == label and palette.offers_click(path) and palette.has_bounds(path)
        ]
        # A local result can disappear when the workspace answers. Wait for
        # one visible match to survive a refresh of the same query.
        if len(rows) != 1 or read_text(shell, field) != query:
            candidate = None
            continue
        if candidate != rows[0]:
            candidate = rows[0]
            continue
        # Live search can replace the initial local result. Re-read the
        # list only when AT-SPI explicitly refused or removed that row.
        before_windows = session_windows(shell)
        try:
            result = shell.call(rows[0], "org.a11y.atspi.Action.DoAction", "0")
        except CheckError as error:
            if "org.freedesktop.DBus.Error.UnknownObject" in str(error):
                continue
            raise
        if "false" in result:
            continue
        if "true" not in result:
            raise CheckError(f"unexpected activation reply for {query!r}: {result}")
        # One accepted activation launches the app; wait for it rather than
        # launching a second copy from another row.
        return opened_window(
            address, shell, before_buses, before_pids, before_windows, app_name
        )
    raise CheckError(f"no {query!r} row accepted its activation; session log: {app_log(app_name)}")


def all_pids() -> list[int]:
    return [
        int(entry.name) for entry in Path("/proc").iterdir() if entry.name.isdigit()
    ]


def session_windows(shell: AtspiClient) -> set[str]:
    """The windows the session exports now: its root's children."""
    try:
        children = shell.call(ROOT_PATH, "org.a11y.atspi.Accessible.GetChildren")
    except CheckError:
        return set()
    return set(PATH_RE.findall(children)) - {ROOT_PATH}


def package_id_for(app_name: str) -> str | None:
    """The installed package the palette calls APP_NAME, from its signed manifest."""
    roots = [Path("/usr/share/tilo-apps/pkgs"), Path.home() / ".local/share/tilo-apps/payload"]
    for root in roots:
        if not root.is_dir():
            continue
        for manifest in sorted(root.glob("*/manifest.toml")):
            try:
                with manifest.open("rb") as source:
                    package = tomllib.load(source).get("package", {})
            except (OSError, tomllib.TOMLDecodeError):
                continue
            if package.get("name") == app_name and isinstance(package.get("id"), str):
                return package["id"]
    return None


def process_package(pid: int) -> str | None:
    """Read only the launcher's package identity into the comparison."""
    try:
        entries = Path(f"/proc/{pid}/environ").read_bytes().split(b"\0")
    except OSError:
        return None
    for entry in entries:
        if entry.startswith(b"TILO_PACKAGE_ID="):
            return entry.partition(b"=")[2].decode(errors="replace")
    return None


def new_app_process(before: set[int], app_name: str) -> int:
    """The process drawing a window the launch opened: the newest one carrying the
    package id the launcher sets, else the newest tilolang runtime process. A
    window process started ahead of the launch carries the package id already."""
    packaged: list[int] = []
    runtime: list[int] = []
    wanted = package_id_for(app_name)
    for pid in all_pids():
        if pid == os.getpid():
            continue
        package = process_package(pid)
        if package and (not wanted or package == wanted):
            packaged.append(pid)
            continue
        if pid in before:
            continue
        try:
            cmdline = Path(f"/proc/{pid}/cmdline").read_bytes()
        except OSError:
            continue
        if b"tilolang-process" in cmdline or b"/payload/" in cmdline:
            runtime.append(pid)
    # A process that was already running for this package is the window process
    # the launch took up; otherwise the launch started a new one.
    fresh = [pid for pid in packaged if pid not in before] or packaged or runtime
    return max(fresh) if fresh else 0


def opened_window(
    address: str,
    shell: AtspiClient,
    before_buses: set[str],
    before_pids: set[int],
    before_windows: set[str],
    app_name: str,
) -> tuple[str, int]:
    """The window the launch opened and the process behind it.

    A Tilo app's window is a window of the session's own AT-SPI application,
    exported from the tree its process sent over its shell-ui connection, and
    named ``bus@path``; the session's own new adapter connections carry the
    session's pid and are not the app. A program that is not a Tilo app joins
    the bus as an application of its own."""
    compositor = shell_pid()
    deadline = time.monotonic() + LAUNCH_TIMEOUT_SECONDS
    while time.monotonic() < deadline:
        for bus, pid in bus_pids(address).items():
            if bus in before_buses:
                continue
            process = app_behind(pid)
            if process == compositor:
                continue
            if is_app_connection(AtspiClient(address, bus)):
                return bus, process
        for window in sorted(session_windows(shell) - before_windows):
            return f"{shell.bus_name}@{window}", new_app_process(before_pids, app_name)
        time.sleep(POLL_SECONDS * 4)
    seen = []
    for bus, pid in sorted(bus_pids(address).items()):
        if bus in before_buses:
            continue
        process = app_behind(pid)
        try:
            name = AtspiClient(address, bus).property(ROOT_PATH, "Name").strip()
        except CheckError as error:
            name = f"no application node: {error}"
        seen.append(f"{bus} (pid {pid}, process {process} {process_command(process)}): {name}")
    names = sorted({value.strip() for value in session_windows(shell)})
    raise CheckError(
        f"{app_name!r} activation was accepted but no new window appeared; "
        f"new connections: {'; '.join(seen) or 'none'}; "
        f"session windows: {', '.join(names) or 'none'}; "
        f"session log: {app_log(app_name)}"
    )


def open_from_launchpad_card(address: str, card: str, app_name: str) -> tuple[str, int]:
    """Activate the empty workspace's card and wait for its window."""
    shell = shell_client(address)
    before_buses = set(bus_pids(address))
    before_pids = set(all_pids())
    node = wait_for_shell_node(shell, card)
    before_windows = session_windows(shell)
    result = shell.call(node, "org.a11y.atspi.Action.DoAction", "0")
    if "true" not in result:
        raise CheckError(f"AT-SPI launchpad card {card!r} was rejected: {result.strip()}")
    return opened_window(address, shell, before_buses, before_pids, before_windows, app_name)


def check_launch(client: AtspiClient, pid: int, app_name: str, expected: tuple[str, ...]) -> None:
    """Check the requested page, or identify the app for a plain launch."""
    # A hosted window can have a page title and a shared runtime process.
    # Its first frame can also precede delivery of the requested action.
    if expected:
        wait_for_tree(client, expected, app_name)
        return
    root_name = client.property(client.root, "Name")
    identity = f"{root_name} {process_command(pid)}"
    package = package_id_for(app_name)
    if app_name.casefold() not in identity.casefold() and not (
        package and process_package(pid) == package
    ):
        raise CheckError(f"the launcher opened {root_name.strip()} (pid {pid}), not {app_name}")


def app_labels(client: AtspiClient) -> dict[str, str]:
    """Snapshot a hosted window in one call. Standalone apps may lack a cache."""
    if client.root == ROOT_PATH:
        return {path: property_text(value) or "" for path, value in client.tree().items()}
    return {path: name for path, (name, _) in window_nodes(client).items()}


def app_names(address: str, bus: str) -> list[str]:
    client = AtspiClient(address, bus)
    deadline = time.monotonic() + START_TIMEOUT_SECONDS
    while True:
        try:
            return [name for name in app_labels(client).values() if name.strip()]
        except CheckError:
            if time.monotonic() >= deadline:
                raise
            time.sleep(POLL_SECONDS)


def click_in_app(
    address: str, bus: str, name: str, timeout: float, *, focus_only: bool = False
) -> None:
    """Click NAME, or focus its visible control for a real keyboard press."""
    client = AtspiClient(address, bus)
    deadline = time.monotonic() + timeout
    last_error = CheckError(f"no node named {name!r} appeared")
    requested = None
    while time.monotonic() < deadline:
        try:
            matches = [path for path, label in app_labels(client).items() if label == name]
            candidates = [path for path in matches if client.offers_click(path)]
            if focus_only:
                visible = [path for path in candidates if client.has_bounds(path)]
                if len(visible) != 1:
                    requested = None
                    raise CheckError(
                        f"expected one visible control named {name!r} in {client.root}, "
                        f"found {len(matches)} named, {len(candidates)} clickable, {len(visible)} with bounds"
                    )
                target = visible[0]
                if client.focused(target):
                    return
                # The app selects the control and the compositor hands the
                # window the keyboard on separate frames. Ask once per live
                # target, then observe focus without reissuing the action.
                if target != requested:
                    reply = client.call(target, "org.a11y.atspi.Component.GrabFocus")
                    if "true" not in reply:
                        raise CheckError(f"{name!r} at {target} refused keyboard focus")
                    requested = target
                raise CheckError(f"{name!r} at {target} in {client.root} did not take keyboard focus")
            else:
                client.activate(candidates, name, rendered=client.root != ROOT_PATH)
            return
        except CheckError as error:
            last_error = error
        time.sleep(POLL_SECONDS * 4)
    raise last_error


def type_in_app(address: str, bus: str, text: str) -> None:
    """Set the first editable text field of an opened app to TEXT."""
    client = AtspiClient(address, bus)
    deadline = time.monotonic() + START_TIMEOUT_SECONDS
    while time.monotonic() < deadline:
        tree = client.tree(APP_TREE_NODE_LIMIT)
        for path in tree:
            if "org.a11y.atspi.EditableText" in client.interfaces(path) and client.set_text(path, text):
                return
        time.sleep(POLL_SECONDS * 4)
    raise CheckError("the app exposed no editable text field over AT-SPI")


def tab_lists(shell: AtspiClient) -> list[list[str]]:
    """The desktop's tab strips, in tree order: each strip's tab names. A
    window group's strip is an AT-SPI page tab list."""
    deadline = time.monotonic() + START_TIMEOUT_SECONDS
    while True:
        try:
            tree = shell.tree(SHELL_TREE_NODE_LIMIT)
            lists: list[list[str]] = []
            for path in tree:
                if shell.role(path) != ROLE_PAGE_TAB_LIST:
                    continue
                children = shell.call(path, "org.a11y.atspi.Accessible.GetChildren")
                tabs = []
                for child in PATH_RE.findall(children):
                    if shell.role(child) == ROLE_PAGE_TAB:
                        name = tree.get(child) or shell.property(child, "Name")
                        tabs.append(property_text(name) or "")
                lists.append(tabs)
            return lists
        except CheckError:
            if time.monotonic() >= deadline:
                raise
            time.sleep(POLL_SECONDS)


def single_window_chrome(client: AtspiClient) -> tuple[AtspiClient, AtspiClient]:
    """Find the desktop controls outside the only app window."""
    shell = AtspiClient(client.address, client.bus_name)
    windows = session_windows(shell)
    if client.root not in windows or len(windows) != 2:
        raise CheckError(f"expected just the desktop and {client.root}, found {sorted(windows)}")
    (desktop,) = windows - {client.root}
    return shell, AtspiClient(client.address, f"{client.bus_name}@{desktop}")


def close_front(shell: AtspiClient, chrome: AtspiClient, remaining: set[str]) -> None:
    """Close the active tab through the shell and wait for the expected windows."""
    # Tab chrome can still be changing after navigation. Resolve one target
    # from the same snapshot we checked and never repeat a Close action.
    deadline = time.monotonic() + START_TIMEOUT_SECONDS
    while True:
        targets = chrome.clickable(shell_tree(chrome), "Close")
        if len(targets) == 1:
            break
        if time.monotonic() >= deadline:
            raise CheckError(f"expected one Close control for the open app, found {len(targets)}")
        time.sleep(POLL_SECONDS)
    chrome.activate(targets, "Close", rendered=False)
    wait_for_windows(shell, remaining)


def wait_for_windows(shell: AtspiClient, remaining: set[str]) -> None:
    """Require the requested window to disappear and the others to remain."""
    deadline = time.monotonic() + START_TIMEOUT_SECONDS
    while time.monotonic() < deadline:
        if session_windows(shell) == remaining:
            return
        time.sleep(POLL_SECONDS)
    raise CheckError(f"after Close, expected {remaining}, found {session_windows(shell)}")


def new_tab(address: str, app_name: str) -> None:
    """Duplicate the only window with the desktop shortcut, then close both tabs."""
    bus, _ = open_in_session(address, app_name, package=package_id_for(app_name))
    first = AtspiClient(address, bus)
    shell, chrome = single_window_chrome(first)
    before = {chrome.root, first.root}
    # A single window has no visible strip. Wait until its bar accepts commands.
    wait_for_shell_node(chrome, "New tab of this window")
    if app_name == "Browser":
        wait_for_keyboard_focus(first, ADDRESS_FIELD, START_TIMEOUT_SECONDS * 3)
    print("READY", flush=True)
    deadline = time.monotonic() + START_TIMEOUT_SECONDS
    tabs = []
    while time.monotonic() < deadline:
        windows = session_windows(shell)
        if before < windows and len(windows - before) == 1:
            tabs = tab_lists(chrome)
            if len(tabs) == 1 and len(tabs[0]) == 2:
                left, right = tabs[0]
                if left and left == right:
                    break
        time.sleep(POLL_SECONDS * 4)
    else:
        raise CheckError(
            f"Super+T in {app_name} did not produce two tabs of the app in one strip: "
            f"windows {session_windows(shell)}, tabs {tabs}"
        )
    if app_name == "Browser":
        # The strip appears before the duplicate's first frame. Prove that
        # it can receive input, just as we did for the original window.
        (duplicate,) = windows - before
        second = AtspiClient(address, f"{shell.bus_name}@{duplicate}")
        wait_for_keyboard_focus(second, ADDRESS_FIELD, START_TIMEOUT_SECONDS * 3)
    # The host keeps the last phase reached in its failure summary.
    print("Closing duplicate tab", flush=True)
    close_front(shell, chrome, before)
    print("Closing original tab", flush=True)
    close_front(shell, chrome, {chrome.root})
    print(f"AT-SPI external client passed: Super+T in {app_name} opened a second tab")


def close_window(client: AtspiClient, pid: int) -> None:
    """Return a single-window scenario to the empty workspace through the shell."""
    if client.root == ROOT_PATH:
        close_app(pid)
        return
    close_hosted_window(client)


def close_hosted_window(client: AtspiClient) -> None:
    # Hosted apps reuse spare processes. Their PIDs need not identify the window.
    if client.root == ROOT_PATH:
        raise CheckError("expected a hosted window (BUS@PATH)")
    shell, chrome = single_window_chrome(client)
    close_front(shell, chrome, {chrome.root})


def close_package_window(client: AtspiClient, app_id: str) -> None:
    """Close the package's one tab even when the session exports other surfaces."""
    shell = AtspiClient(client.address, client.bus_name)
    windows = session_windows(shell)
    if client.root not in windows:
        raise CheckError(f"{app_id} has no hosted window at {client.root}")
    tabs = [w for w in json.loads(command("tilo-control", "windows", "--json"))
            if w.get("app_id") == app_id]
    if len(tabs) != 1:
        raise CheckError(f"expected one tab for {app_id}, found {len(tabs)}")
    tab = tabs[0]
    resource = tab.get("resource") or f"desktop:tab:{tab['tab']}"
    command("tilo", "do", f"{resource}#close-tab")
    wait_for_windows(shell, windows - {client.root})


def close_app(pid: int) -> None:
    """End the app the session opened, so the next scenario starts clean.

    A launch whose process could not be named (0) is left to the session: the
    window closes with the scenario's next open, and nothing is signalled to a
    process group."""
    if pid <= 0:
        return
    try:
        os.kill(pid, signal.SIGTERM)
    except ProcessLookupError:
        return
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return
        time.sleep(POLL_SECONDS)
    try:
        os.kill(pid, signal.SIGKILL)
    except ProcessLookupError:
        pass


def wait_for_tree(
    client: AtspiClient, names: tuple[str, ...], subject: str, *, timeout: float = START_TIMEOUT_SECONDS,
) -> dict[str, str]:
    """Match all names in one frame of this window, including a page opened by Search."""
    deadline = time.monotonic() + timeout
    latest: dict[str, str] = {}
    while time.monotonic() < deadline:
        try:
            latest = app_labels(client)
        except CheckError:
            time.sleep(POLL_SECONDS)
            continue
        if all(name in latest.values() for name in names):
            return latest
        time.sleep(POLL_SECONDS)
    observed = "\n".join(sorted(set(latest.values())))
    raise CheckError(
        f"{subject}: tree never exposed {', '.join(names)}; "
        f"observed AT-SPI names:\n{observed}"
    )


def exercise(scenario: Scenario, address: str, *, check_network: bool = False) -> None:
    print(f"AT-SPI: opening {scenario.app_id}", flush=True)
    bus_name, pid = open_in_session(address, scenario.app_name)
    client = AtspiClient(address, bus_name)
    try:
        initial = wait_for_reachable(client, (scenario.root, *scenario.required), scenario.app_id)
        client.click(initial, scenario.action)
        wait_for_tree(client, scenario.after_action, scenario.app_id)
        if check_network:
            settings_network(client)
    except CheckError as error:
        raise CheckError(f"{scenario.app_id}: {error}") from error
    finally:
        close_window(client, pid)
    print(f"AT-SPI external client passed: {scenario.app_id} ({scenario.action} action round trip)")


def serve_page(title: str) -> tuple[http.server.ThreadingHTTPServer, str, list[str]]:
    """Serve one page on loopback; return the server, its URL and the paths requested."""
    escaped = html.escape(title)
    body = (
        f"<!doctype html><html><head><meta charset=utf-8><title>{escaped}</title></head>"
        f"<body><h1>{escaped}</h1><p>Served from this machine.</p></body></html>"
    ).encode()
    requests: list[str] = []

    class Page(http.server.BaseHTTPRequestHandler):
        def do_GET(self) -> None:  # noqa: N802 - the stdlib's handler name
            requests.append(self.path)
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, format: str, *args: object) -> None:  # noqa: A002
            return

    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Page)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server, f"http://127.0.0.1:{server.server_address[1]}/", requests


ADDRESS_FIELD = "Address and search"


def wait_for_keyboard_focus(client: AtspiClient, field: str, timeout: float) -> None:
    """Give the editable FIELD keyboard focus and wait until it has it.

    An app publishes its accessibility tree from its first layout, but the
    compositor maps its window, and hands it the keyboard, only once its first
    frame is presented. On a software-rendered VM that is seconds later, and
    keys pressed in between land on whatever had focus before: an address
    typed then reaches Browser with its first characters missing, and
    ``tp://…`` is no web address. AccessKit reports a node focused only while
    its window holds keyboard focus, so the focused state is the signal that
    real key presses will arrive."""
    deadline = time.monotonic() + timeout
    previous = None
    while True:
        try:
            if client.root == ROOT_PATH:
                target = next(
                    (path for path, name in app_labels(client).items()
                     if is_typing_target(client, path, name, field)),
                    None,
                )
                missing = "not present"
            else:
                # The first layout can replace the field. Match its name
                # and editable interface in the same window snapshot.
                nodes = window_nodes(client)
                editable = [path for path, (_, interfaces) in nodes.items()
                            if "org.a11y.atspi.EditableText" in interfaces]
                target = next((path for path in editable if nodes[path][0] == field), None)
                missing = f"not present among {len(nodes)} nodes ({len(editable)} editable)"
            if target is not None:
                if target != previous:
                    client.call(target, "org.a11y.atspi.Component.GrabFocus", check=False)
                if client.focused(target):
                    return
            previous = target
            what = missing if target is None else "not focused"
        except CheckError as error:
            what = str(error)
        if time.monotonic() >= deadline:
            raise CheckError(f"Browser's editable {field!r} in {client.root}: {what}; "
                             f"session log: {app_log('Browser')}")
        time.sleep(POLL_SECONDS * 4)


def load_page(address: str, title: str) -> str:
    """Open Browser, hand the address to the caller's keyboard, and require the
    engine to load the page this process serves."""
    server, url, requests = serve_page(title)
    try:
        bus_name, pid = open_in_session(address, "Browser")
        client = AtspiClient(address, bus_name)
        try:
            wait_for_keyboard_focus(client, ADDRESS_FIELD, START_TIMEOUT_SECONDS * 3)
            print(f"ready {url}", flush=True)
            try:
                wait_for_tree(client, (title,), "Browser", timeout=PAGE_TIMEOUT_SECONDS)
            except CheckError as error:
                raise CheckError(
                    f"{error}; the page server saw {requests or 'no request'}; "
                    f"session log: {app_log('Browser')}"
                ) from error
            if not requests:
                raise CheckError(f"Browser showed {title!r} without fetching {url}")
            print("Browser fetched the page and exposed its title", flush=True)
            return url
        finally:
            failure = sys.exc_info()[1]
            try:
                close_window(client, pid)
            except CheckError as error:
                if failure is None:
                    raise CheckError(f"closing Browser failed: {error}") from error
                print(f"closing Browser also failed: {error}", file=sys.stderr)
    finally:
        server.shutdown()


# Settings' English labels for NetworkManager's connectivity verdicts.
CONNECTIVITY_LABELS = {
    "full": "Connected to the internet",
    "limited": "Limited connectivity",
    "portal": "Sign-in required",
    "none": "Offline",
    "unknown": "Connectivity not checked",
}
SETTINGS_APP_NAME = "Settings"
SETTINGS_APP_ID = "so.tilo.settings"
NETWORK_PANE = "Network"
NETWORK_TIMEOUT_SECONDS = 45
# Settings words a failed host read "Can't …"; none may appear when nmcli
# itself answers on the same device.
READ_ERROR_MARKERS = ("Can't", "Can\u2019t")


def split_terse(line: str) -> list[str]:
    """Split one ``nmcli -t`` row on unescaped colons."""
    fields, current, escaped = [], [], False
    for char in line:
        if escaped:
            current.append(char)
            escaped = False
        elif char == "\\":
            escaped = True
        elif char == ":":
            fields.append("".join(current))
            current = []
        else:
            current.append(char)
    fields.append("".join(current))
    return fields


@dataclass(frozen=True)
class NetworkExpectation:
    connectivity: str
    wifi: str | None
    wired: bool


def network_expectation(devices: str, connectivity: str) -> NetworkExpectation:
    """What Settings must show, from ``nmcli -t -f TYPE,STATE,CONNECTION
    device status`` and ``nmcli -t networking connectivity``."""
    wifi = None
    wired = False
    for line in devices.splitlines():
        fields = split_terse(line)
        if len(fields) < 3 or fields[1] != "connected":
            continue
        if fields[0] == "wifi" and wifi is None and fields[2] not in ("", "--"):
            # CONNECTION names a saved profile. The row shows the active SSID,
            # which can differ after a rename or when two profiles share a name.
            rows = command("nmcli", "-t", "-f", "IN-USE,SSID", "device", "wifi", "list", "--rescan", "no")
            active = [split_terse(row) for row in rows.splitlines()]
            ssid = next((name for mark, name in active if mark == "*" and name), None)
            if not ssid:
                raise CheckError("nmcli reports connected Wi-Fi without an active network")
            wifi = f"Connected to {ssid}"
        elif fields[0] == "ethernet":
            wired = True
    verdict = connectivity.strip().lower()
    if verdict not in CONNECTIVITY_LABELS:
        raise CheckError(f"nmcli reported an unknown connectivity verdict {verdict!r}")
    if wifi is None and not wired:
        raise CheckError(
            "nmcli reports no connected Wi-Fi or wired link; "
            f"the network check needs one:\n{devices}"
        )
    return NetworkExpectation(CONNECTIVITY_LABELS[verdict], wifi, wired)


def network_mismatches(names: list[str], expected: NetworkExpectation) -> list[str]:
    """What the Network pane's AT-SPI names lack or wrongly contain."""
    # gdbus quotes a name with single quotes, or double quotes when the
    # name itself holds an apostrophe.
    texts = [
        single or double
        for name in names
        for single, double in re.findall(r"'([^']*)'|\"([^\"]*)\"", name)
    ]
    problems = []
    if expected.connectivity not in texts:
        problems.append(f"connectivity {expected.connectivity!r}")
    if expected.wifi and expected.wifi not in texts:
        problems.append(f"Wi-Fi status {expected.wifi!r}")
    errors = [text for text in texts if text.startswith(READ_ERROR_MARKERS)]
    if errors:
        problems.append(f"no read error, but it shows {errors!r}")
    return problems


def select_settings_pane(client: AtspiClient, pane: str) -> None:
    # The pane's heading can have the same name as its navigation entry.
    tree = wait_for_reachable(
        client, (pane,), SETTINGS_APP_NAME, SHELL_TREE_NODE_LIMIT, clickable=True,
    )
    client.click(tree, pane)


def confirm_shell_action(shell: AtspiClient, app: AtspiClient, action: str) -> None:
    """Accept one prompt in the disposable guest and wait for it to close."""
    # Take the prompt and its originating window from one accessibility
    # snapshot. Both expose "New note", but only the prompt may be pressed.
    exclude = app.root if shell.bus_name == app.bus_name else None
    accepted = False
    buttons = []
    deadline = time.monotonic() + START_TIMEOUT_SECONDS
    while time.monotonic() < deadline:
        labels = window_nodes(shell, exclude=exclude)
        buttons = [
            path for path, (name, _) in labels.items()
            if name == action and shell.offers_click(path) and shell.has_bounds(path)
        ]
        if accepted:
            if not buttons:
                return
        elif len(buttons) == 1:
            shell.activate(buttons, action, rendered=False)
            accepted = True
        time.sleep(POLL_SECONDS * 4)
    if accepted:
        raise CheckError(f"the shell confirmation for {action!r} stayed open")
    raise CheckError(f"the shell offered {len(buttons)} confirmations for {action!r}")


def settings_device_code(address: str) -> str:
    """Copy a one-use ticket from Settings in the disposable issuing guest."""
    bus, _ = open_in_session(address, SETTINGS_APP_NAME, package=SETTINGS_APP_ID)
    settings = AtspiClient(address, bus)
    try:
        select_settings_pane(settings, "Devices and access")
        try:
            click_in_app(address, bus, "Add a device", START_TIMEOUT_SECONDS)
        except CheckError as error:
            # The issuer's window can contain a one-use ticket. Report only
            # the known states of the pane, never the tree or its contents.
            names = set(app_labels(settings).values())
            if "Devices and access could not be read" in names:
                raise CheckError("Settings cannot read the device list") from error
            if "Sign in to Tilo" in names and "Sign in" in names:
                raise CheckError("Settings shows the signed-out pane after setup") from error
            raise
        # A press in Settings issues the ticket directly. Its visible Copy
        # button appears only once the device has returned a code.
        click_in_app(address, bus, "Copy code", START_TIMEOUT_SECONDS)
        display = f"WAYLAND_DISPLAY=tilo-privileged-{shell_pid()}"
        deadline = time.monotonic() + START_TIMEOUT_SECONDS
        while time.monotonic() < deadline:
            code = command("timeout", "3", "env", display, "wl-paste", "--no-newline", check=False)
            if code.startswith("tilo1") and not any(c.isspace() for c in code):
                return code
            time.sleep(POLL_SECONDS * 4)
        raise CheckError("Copy code did not put a device ticket on the clipboard")
    finally:
        # End the pairing view before the shared desktop reaches the new
        # device. Killing a hosted process leaves its Settings tab behind.
        close_package_window(settings, SETTINGS_APP_ID)


def settings_network(client: AtspiClient) -> None:
    devices = command("nmcli", "-t", "-f", "TYPE,STATE,CONNECTION", "device", "status")
    connectivity = command("nmcli", "-t", "networking", "connectivity")
    expected = network_expectation(devices, connectivity)
    select_settings_pane(client, NETWORK_PANE)
    deadline = time.monotonic() + NETWORK_TIMEOUT_SECONDS
    problems: list[str] = ["the pane was never read"]
    names: list[str] = []
    while time.monotonic() < deadline:
        try:
            tree = client.tree(SHELL_TREE_NODE_LIMIT)
            names = list(tree.values())
            # ListRow publishes its secondary line as its description. Another
            # link being connected cannot establish that the cable is live.
            if expected.wifi:
                names.extend(client.property(path, "Description") for path in client.named(tree, "Wi-Fi"))
            wired = [client.property(path, "Description") for path in client.named(tree, "Wired network")]
        except CheckError:
            time.sleep(POLL_SECONDS * 4)
            continue
        problems = network_mismatches(names, expected)
        if expected.wired and not any("'Connected'" in value for value in wired):
            problems.append("a connected wired status")
        if not problems:
            break
        time.sleep(POLL_SECONDS * 10)
    if problems:
        observed = "\n".join(sorted({name.strip() for name in names if name.strip()}))
        raise CheckError(
            f"Settings' Network pane disagrees with nmcli ({expected}): it lacks "
            f"{'; '.join(problems)}; observed AT-SPI names:\n{observed}\n"
            f"session log: {app_log(SETTINGS_APP_NAME)}"
        )
    print(f"Settings network status matches nmcli: {expected}")


FOCUSED_STATE_BIT = 1 << 12
TYPING_TIMEOUT_SECONDS = 30
TYPING_TREE_NODE_LIMIT = 512


def text_reply(reply: str) -> str | None:
    """The string in a gdbus `Text.GetText` reply such as `('hi',)`."""
    match = re.match(r"\('(.*)',\)\s*$", reply.strip(), re.S)
    if not match:
        return None
    return match.group(1).replace("\\'", "'").replace("\\\\", "\\")


def window_nodes(
    client: AtspiClient, *, exclude: str | None = None,
) -> dict[str, tuple[str, list[str]]]:
    """Read names and interfaces in one round trip, scoped to this window.

    The session hosts multiple windows on one bus. Follow the parent links
    from Cache.GetItems so another window can't satisfy a document check.
    """
    reply = command(
        "busctl", "--json=short", f"--address={client.address}", "call", client.bus_name,
        "/org/a11y/atspi/cache", "org.a11y.atspi.Cache", "GetItems",
    )
    items, = json.loads(reply)["data"]
    children: dict[str, list[str]] = {}
    nodes = {}
    for obj, _, parent, _, _, interfaces, name, *_ in items:
        path = obj[1]
        children.setdefault(parent[1], []).append(path)
        nodes[path] = (name, interfaces)
    if client.root == ROOT_PATH and exclude is None:
        return nodes
    if client.root != ROOT_PATH and client.root not in nodes:
        raise CheckError(f"window {client.root} missing from the AT-SPI cache")
    result = {}
    pending = [client.root] if client.root in nodes else list(children.get(client.root, ()))
    while pending:
        path = pending.pop()
        if path != exclude and path not in result:
            result[path] = nodes[path]
            pending.extend(children.get(path, ()))
    return result


def read_text(client: AtspiClient, path: str) -> str | None:
    reply = client.call(path, "org.a11y.atspi.Text.GetText", "--", "0", "-1", check=False)
    return text_reply(reply)


def text_nodes(client: AtspiClient) -> dict[str, str]:
    """Every node exposing AT-SPI Text, with its whole current text."""
    texts: dict[str, str] = {}
    for path, (_, interfaces) in window_nodes(client).items():
        if "org.a11y.atspi.Text" not in interfaces:
            continue
        text = read_text(client, path)
        if text is not None:
            texts[path] = text
    return texts


def is_typing_target(client: AtspiClient, path: str, name: str | None, field: str | None) -> bool:
    """Whether `path` is where a new document takes typing: the editable text
    field named FIELD when the app names one, else its document."""
    if field is not None:
        return (
            name == field
            and "org.a11y.atspi.EditableText" in client.interfaces(path)
        )
    return client.role(path) in DOCUMENT_ROLES and "Component" in client.interfaces(path)


@contextmanager
def editor_window(client: AtspiClient, pid: int, *, leave_open: bool = False) -> Iterator[None]:
    """Keep the edit failure when a prompt or a stalled app blocks Close too."""
    failure = None
    try:
        yield
    except CheckError as error:
        failure = error
        raise
    finally:
        if failure is not None or not leave_open:
            try:
                close_window(client, pid)
            except CheckError as cleanup:
                if failure is None:
                    raise
                raise CheckError(f"{failure}\nClosing the editor also failed: {cleanup}") from failure


def prepare_typing(
    address: str, app_name: str, create: str, state: Path, field: str | None = None
) -> None:
    """Open APP_NAME, activate CREATE (its new-document action) and give the
    document — or its editable FIELD, for an app whose document is a list of
    blocks — keyboard focus, so the next real key presses type into it. The
    app's bus and pid are written to STATE for `typed`."""
    # A recent document and an app can share a search result name. Target
    # the installed package for editing.
    bus_name, pid = open_in_session(address, app_name, package=package_id_for(app_name))
    client = AtspiClient(address, bus_name)
    new_note = (app_name, create) == ("Notes", "New note")
    with editor_window(client, pid, leave_open=True):
        if new_note:
            # The first layout exposes the toolbar before the compositor
            # has mapped this window. Wait for the button to take focus
            # before asking the shell to confirm the action.
            click_in_app(address, bus_name, create, START_TIMEOUT_SECONDS, focus_only=True)
        click_in_app(address, bus_name, create, START_TIMEOUT_SECONDS)
        if new_note:
            confirm_shell_action(shell_client(address), client, create)

        # The prompt can disappear before the new editor replaces the old
        # one. A focused block in the previous note is unsafe to type into.
        title = None
        block_lengths = []
        deadline = time.monotonic() + START_TIMEOUT_SECONDS
        while True:
            try:
                labels = app_labels(client)
                title = labels.get(client.root)
                if not new_note or title == "Untitled":
                    targets = [
                        path for path, name in labels.items()
                        if is_typing_target(client, path, name, field)
                    ]
                    # Previous notes can also be Untitled. A new Notes
                    # document starts with a single empty paragraph.
                    if new_note:
                        blocks = [read_text(client, path) for path in targets]
                        block_lengths = [len(text) if text is not None else None for text in blocks]
                        if blocks != [""]:
                            targets = []
                    if targets:
                        target = targets[0]
                        if not client.focused(target):
                            client.call(target, "org.a11y.atspi.Component.GrabFocus")
                        if client.focused(target):
                            break
            except CheckError:
                if time.monotonic() >= deadline:
                    raise
            if time.monotonic() >= deadline:
                raise CheckError(
                    f"{app_name}: {create!r} did not focus the new editor; "
                    f"window {title!r}, field {field!r}, block lengths {block_lengths}; "
                    f"session log: {app_log(app_name)}"
                )
            time.sleep(POLL_SECONDS * 4)
    state.write_text(f"{bus_name} {pid}\n")
    print(f"{app_name}: a new document has keyboard focus; type into it now")


MEDIA_UNREACHABLE = "document media service is"


@contextmanager
def prepared_editor(address: str, state: Path, *, keep_open: bool = False) -> Iterator[AtspiClient]:
    """Consume the window saved by prepare_typing for the next document check."""
    bus_name, pid_text = state.read_text().split()
    client = AtspiClient(address, bus_name)
    try:
        with nullcontext() if keep_open else editor_window(client, int(pid_text)):
            yield client
    finally:
        state.unlink(missing_ok=True)


def check_present(address: str, state: Path, app_name: str, name: str) -> None:
    """APP_NAME's document opened by `prepare_typing` gained a node named NAME (an
    image block is named after its alt text), and the app's launch reached
    the document media service that keeps such content with the document."""
    deadline = time.monotonic() + TYPING_TIMEOUT_SECONDS
    with prepared_editor(address, state) as client:
        while time.monotonic() < deadline:
            try:
                pictures = client.named(client.tree(TYPING_TREE_NODE_LIMIT), name)
                if any(
                    re.fullmatch(
                        r"tilo-blob://[0-9a-f]{64}",
                        property_text(client.property(path, "Description")) or "",
                    )
                    for path in pictures
                ):
                    break
            except CheckError:
                pass
            time.sleep(POLL_SECONDS * 4)
        else:
            raise CheckError(f"the document never showed {name!r} with a stored picture address")
        log = app_log(app_name)
        if MEDIA_UNREACHABLE in log:
            raise CheckError(f"the app could not reach the document media service: {log}")
        print(f"the document shows {name!r}, kept by the document media service")


def check_typed(
    address: str, state: Path, expected: str, status: str | None = None,
    *, keep_open: bool = False,
) -> None:
    """The document opened by `prepare_typing` holds exactly EXPECTED and,
    with STATUS, the app names its save state STATUS and no other."""
    deadline = time.monotonic() + TYPING_TIMEOUT_SECONDS
    texts: dict[str, str] = {}
    with prepared_editor(address, state, keep_open=keep_open) as client:
        while time.monotonic() < deadline:
            try:
                texts = text_nodes(client)
            except CheckError:
                texts = {}
            if expected in texts.values():
                print(f"typed text reads back exactly ({len(expected)} characters)")
                if status is not None:
                    # Saving starts once the typing ends: the save state gets
                    # its own window rather than what reading the text left.
                    check_save_status(
                        client, status, time.monotonic() + SAVE_TIMEOUT_SECONDS
                    )
                return
            time.sleep(POLL_SECONDS * 4)
        seen = sorted({(len(text), text[:80]) for text in texts.values() if text})
        raise CheckError(f"typed {len(expected)} characters, but the document holds (length, prefix) {seen!r}")


SESSION_LOG = Path.home() / ".local/state/tilo/session-logs/latest.log"
HISTORY_BUTTON = "History of this window"


def session_log_lines() -> list[str]:
    try:
        return SESSION_LOG.read_text(errors="replace").splitlines()
    except OSError:
        return []


def wait_for_log_line(start: int, needle: str, subject: str, timeout: float) -> str:
    """The first session log line after line START that holds NEEDLE."""
    deadline = time.monotonic() + timeout
    while True:
        for line in session_log_lines()[start:]:
            if needle in line:
                return re.sub(r"\x1b\[[0-9;]*m", "", line).strip()
        if time.monotonic() >= deadline:
            raise CheckError(f"{subject}: the session log never showed {needle!r}")
        time.sleep(POLL_SECONDS * 4)


def history_count(shell: AtspiClient) -> int | None:
    """The number shown once History offers actions in the same frame."""
    labels = [name for name, _ in window_nodes(shell).values()]
    if "Actions for this change" in labels:
        for label in labels:
            if count := re.fullmatch(r"([1-9][0-9]*(?:,[0-9]{3})*) changes?", label):
                return int(count[1].replace(",", ""))
    return None


def reopen_history(address: str, app_name: str, package: str, expect_text: str) -> None:
    """Open APP_NAME again on the document typed into before, require that it shows
    EXPECT_TEXT, then time the window action until History lists changes."""
    start = len(session_log_lines())
    bus_name, pid = open_in_session(address, app_name, package=package)
    client = AtspiClient(address, bus_name)
    with editor_window(client, pid):
        startup = wait_for_log_line(
            start, f"stderr] APP-STARTUP app={package} ", app_name, LAUNCH_TIMEOUT_SECONDS)
        print(startup)
        deadline = time.monotonic() + START_TIMEOUT_SECONDS
        texts: dict[str, str] = {}
        while expect_text not in texts.values():
            if time.monotonic() >= deadline:
                longest = max(texts.values(), key=len, default="")
                common = len(os.path.commonprefix((longest, expect_text)))
                raise CheckError(
                    f"{app_name} reopened with {len(longest)} characters, "
                    f"expected {len(expect_text)}; first {common} match"
                )
            time.sleep(POLL_SECONDS * 4)
            try:
                texts = text_nodes(client)
            except CheckError:
                texts = {}
        shell, chrome = single_window_chrome(client)
        # Find the button before measuring the press. History belongs to
        # the shell and can open in a new surface on the same connection.
        lookup = time.monotonic()
        buttons = chrome.clickable(shell_tree(chrome), HISTORY_BUTTON)
        started = time.monotonic()
        chrome.activate(buttons, HISTORY_BUTTON, rendered=False)
        pressed = time.monotonic()
        reads = 0
        while time.monotonic() - started < START_TIMEOUT_SECONDS:
            reads += 1
            if changes := history_count(shell):
                elapsed = round((time.monotonic() - started) * 1000)
                print(f"AT-SPI History app={package} changes={changes} ms={elapsed} "
                      f"lookup_ms={round((started - lookup) * 1000)} "
                      f"press_ms={round((pressed - started) * 1000)} reads={reads}")
                break
            time.sleep(POLL_SECONDS)
        else:
            raise CheckError(f"{app_name} History did not list changes with actions")


SAVE_STATES = ("Saved", "Saving…", "Save failed", "Not saved")
SAVE_TIMEOUT_SECONDS = 30


def check_save_status(client: AtspiClient, expected: str, deadline: float) -> None:
    """The app's save-state node reads EXPECTED, and none reads another state."""
    shown: list[str] = []
    while time.monotonic() < deadline:
        try:
            names = {name for name, _ in window_nodes(client).values()}
        except CheckError:
            time.sleep(POLL_SECONDS * 4)
            continue
        shown = [state for state in SAVE_STATES if state in names]
        if shown == [expected]:
            print(f"save state reads {expected!r}")
            return
        time.sleep(POLL_SECONDS * 4)
    raise CheckError(f"save state should read {expected!r}, but the app shows {shown!r}")


def property_text(reply: str) -> str | None:
    """The string in a gdbus `Properties.Get` reply such as `(<'Level 2'>,)`."""
    match = re.match(r"\(<\s*'(.*)'\s*>,\)\s*$", reply.strip(), re.S)
    if not match:
        return None
    return match.group(1).replace("\\'", "'").replace("\\\\", "\\")


def check_described(address: str, state: Path, name: str, expected: str) -> None:
    """The document opened by `prepare_typing` has a node named NAME whose
    accessible description is EXPECTED: how a screen reader learns structure
    the text alone does not carry, such as how deep a block is nested."""
    deadline = time.monotonic() + TYPING_TIMEOUT_SECONDS
    seen: set[str] = set()
    with prepared_editor(address, state) as client:
        while time.monotonic() < deadline:
            try:
                for path, label in app_labels(client).items():
                    if label != name:
                        continue
                    description = property_text(client.property(path, "Description"))
                    if description == expected:
                        print(f"{name!r} reads {expected!r}")
                        return
                    seen.add(repr(description))
            except CheckError:
                pass
            time.sleep(POLL_SECONDS * 4)
        raise CheckError(f"no node named {name!r} reads {expected!r}; saw {sorted(seen)}")


SCREEN_COORDS = "0"
WINDOW_COORDS = "1"


def extents_reply(reply: str) -> tuple[int, int, int, int] | None:
    """The rectangle in a gdbus `Component.GetExtents` reply such as `((0, 0, 1280, 800),)`."""
    match = re.match(r"\(\(\s*(-?\d+),\s*(-?\d+),\s*(-?\d+),\s*(-?\d+)\s*\),\)\s*$", reply.strip())
    if not match:
        return None
    x, y, w, h = (int(value) for value in match.groups())
    return x, y, w, h


def keyboard_rect(width: float, height: float) -> tuple[float, float, float, float]:
    """Where the compositor docks the on-screen keyboard on a WIDTH x HEIGHT
    output: bottom-anchored and centred, at most 960 wide, 40% of the height
    within 220..380, with a 20 px margin."""
    margin = min(20.0, width / 20.0)
    w = min(max(width - margin * 2.0, 1.0), 960.0)
    h = min(min(max(height * 0.40, 220.0), 380.0), max(height - margin * 2.0, 1.0))
    return (width - w) / 2.0, max(height - h - margin, 0.0), w, h


def shell_viewport(shell: AtspiClient) -> tuple[int, int]:
    """The compositor's output size, as its own AT-SPI window reports it."""
    largest = None
    for path in shell_tree(shell):
        rect = extents_reply(
            shell.call(path, "org.a11y.atspi.Component.GetExtents", SCREEN_COORDS, check=False)
        )
        if not rect or rect[2] <= 0 or rect[3] <= 0:
            continue
        role = shell.call(path, "org.a11y.atspi.Accessible.GetRoleName", check=False)
        if "'frame'" in role or "'window'" in role:
            return rect[0] + rect[2], rect[1] + rect[3]
        if largest is None or rect[2] * rect[3] > largest[2] * largest[3]:
            largest = rect
    if largest is None:
        raise CheckError("the compositor's AT-SPI tree has no node with on-screen extents")
    # Without a window node, the desktop surface spans the output.
    return largest[0] + largest[2], largest[1] + largest[3]


def search_field(shell: AtspiClient) -> str | None:
    # One snapshot includes the name and interfaces even when a busy session
    # exports more nodes than a bounded live walk can visit.
    for path, (name, interfaces) in window_nodes(shell).items():
        if name == APP_QUERY and "org.a11y.atspi.EditableText" in interfaces:
            return path
    return None


def wait_for_search_field(shell: AtspiClient, *, activated: bool = False) -> str:
    deadline = time.monotonic() + LAUNCH_TIMEOUT_SECONDS
    while time.monotonic() < deadline:
        if field := search_field(shell):
            return field
        time.sleep(POLL_SECONDS * 4)
    if activated:
        raise CheckError(f"{OPEN_APP_ACTION!r} accepted the press but never exposed {APP_QUERY!r}")
    raise CheckError("Search disappeared while waiting for results")


def open_search_field(shell: AtspiClient) -> str:
    """The launcher toggles Search. Leave an existing query field open."""
    if field := search_field(shell):
        return field
    opener = wait_for_shell_node(shell, OPEN_APP_ACTION)
    # The live walk can span several frames while the previous window closes.
    # If Search appeared in the meantime the same press would dismiss it.
    if field := search_field(shell):
        return field
    result = shell.call(opener, "org.a11y.atspi.Action.DoAction", "0")
    if "true" not in result:
        raise CheckError(f"AT-SPI {OPEN_APP_ACTION!r} was rejected: {result.strip()}")
    return wait_for_search_field(shell, activated=True)


def osk_search(address: str, fifo: Path) -> None:
    """Tap the search field on the touchscreen FIFO drives; the on-screen
    keyboard must start and show, and tapping three of its letter keys must
    type into the field, read back over AT-SPI."""
    address = atspi_address()
    shell = shell_client(address)
    width, height = shell_viewport(shell)

    def tap(x: float, y: float) -> None:
        with fifo.open("w") as touch:
            touch.write(f"tap {x / width:.5f} {y / height:.5f}\n")

    try:
        field = open_search_field(shell)
        rect = extents_reply(
            shell.call(field, "org.a11y.atspi.Component.GetExtents", SCREEN_COORDS)
        )
        if not rect or rect[2] <= 0 or rect[3] <= 0:
            raise CheckError(f"the search field has no on-screen extents: {rect}")
        centre = (rect[0] + rect[2] / 2, rect[1] + rect[3] / 2)
        before = read_text(shell, field)
        if before is None:
            raise CheckError("could not read the search field before tapping")
        tap(*centre)
        # The keyboard is a session view. Use its actual letter keys so the
        # test follows the layout and scale the person sees.
        word = "cat"
        # Wayland exposes the key bounds relative to the keyboard surface.
        kx, ky, _, _ = keyboard_rect(width, height)
        tree = wait_for_tree(shell, ("On-screen keyboard", *word), "on-screen keyboard")
        targets = []
        for letter in word:
            keys = [path for path, name in tree.items() if name == letter and shell.offers_click(path)]
            if len(keys) != 1:
                raise CheckError(f"expected one {letter!r} key, found {len(keys)}")
            rect = extents_reply(
                shell.call(keys[0], "org.a11y.atspi.Component.GetExtents", WINDOW_COORDS)
            )
            if not rect or rect[2] <= 0 or rect[3] <= 0:
                raise CheckError(f"no touch target for {letter!r}: {rect}")
            targets.append((kx + rect[0] + rect[2] / 2, ky + rect[1] + rect[3] / 2))
        # A FIFO write queues a tap. Wait for the field to reflect each
        # one before sending the next, even when Search replaces the field.
        expected = before
        deadline = time.monotonic() + START_TIMEOUT_SECONDS
        for letter, (x, y) in zip(word, targets, strict=True):
            tap(x, y)
            expected += letter
            while True:
                text = read_text(shell, field)
                if text == expected:
                    break
                if time.monotonic() >= deadline:
                    raise CheckError(f"tapped {letter!r}, expected {expected!r}, read {text!r}")
                time.sleep(POLL_SECONDS)
                field = search_field(shell) or field
        print(f"on-screen keyboard typed {text!r} into the search field")
    finally:
        with fifo.open("w") as touch:
            touch.write("done\n")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument(
        "--payload-root", type=Path, default=Path("/usr/share/tilo-apps/pkgs"),
        help="installed app package directory containing <content-hash>.pkg/manifest.toml",
    )
    parser.add_argument(
        "--runtime-root", type=Path, default=Path("/usr/lib/tilo-runtime"),
        help="where runtime bundles ship, each at <version>/ beside the Tilo runtime "
             "(a tilolang package's entrypoint binary is in its runtime bundle, not its payload)",
    )
    sub = parser.add_subparsers(dest="command")
    scenario = sub.add_parser(
        "scenario",
        help="run one installed app's [accessibility.atspi_acceptance] scenario by its package id",
    )
    scenario.add_argument("app_id")
    scenario.add_argument(
        "--include-others", action="store_true",
        help="require this scenario first, then run every other installed scenario",
    )
    scenario.add_argument(
        "--settings-network", action="store_true",
        help="require the Settings scenario and check Network in that same window",
    )
    opener = sub.add_parser(
        "open",
        help="open an installed app in the session; print its window (BUS@PATH) and pid",
    )
    opener.add_argument("app_name")
    source = opener.add_mutually_exclusive_group()
    source.add_argument("--result", help="choose this search result to open the named app")
    source.add_argument("--package", help="launch this package id directly through tilo open")
    closer = sub.add_parser("close-window", help="close a hosted package and verify its window disappears")
    closer.add_argument("bus")
    closer.add_argument("app_id")
    names = sub.add_parser("names", help="print every accessible name in an opened app's tree")
    names.add_argument("bus")
    clicker = sub.add_parser("click", help="click the node with this accessible name in an opened app")
    clicker.add_argument("bus")
    clicker.add_argument("name")
    clicker.add_argument("--focus-only", action="store_true", help="focus without activating")
    clicker.add_argument("--timeout", type=float, default=LAUNCH_TIMEOUT_SECONDS)
    typer = sub.add_parser("type", help="set the first editable text field of an opened app")
    typer.add_argument("bus")
    typer.add_argument("text")
    sub.add_parser(
        "settings-device-code",
        help="print the one-use code copied in Settings for a second test guest",
    )
    sub.add_parser(
        "settings-network",
        help="require Settings' Network pane to show what nmcli reports on this device",
    )
    typing = sub.add_parser(
        "type-into",
        help="open an installed app, start a new document and focus it for real keyboard input",
    )
    typing.add_argument("app_name")
    typing.add_argument("create", help="the accessible name of the app's new-document action")
    typing.add_argument("--state", type=Path, required=True)
    typing.add_argument(
        "--field",
        help="the accessible name of the editable field a new document types into, "
        "for apps whose document is a list of blocks",
    )
    typed = sub.add_parser("typed", help="check the document `type-into` opened holds exactly TEXT")
    typed.add_argument("text")
    typed.add_argument("--keep-open", action="store_true", help="leave the document open after checking it")
    typed.add_argument("--state", type=Path, required=True)
    typed.add_argument("--status", help="the save state the app must name once the text reads back")
    history = sub.add_parser(
        "reopen-history",
        help="open APP_NAME again, require the typed note, time opening History",
    )
    history.add_argument("app_name")
    history.add_argument("package")
    history.add_argument("--expect-text", required=True)
    described = sub.add_parser(
        "described",
        help="check the document `type-into` opened has a node NAME described as DESCRIPTION",
    )
    described.add_argument("name")
    described.add_argument("description")
    described.add_argument("--state", type=Path, required=True)
    present = sub.add_parser(
        "present",
        help="check APP_NAME's document `type-into` opened shows NAME with a stored picture address",
    )
    present.add_argument("app_name")
    present.add_argument("name")
    present.add_argument("--state", type=Path, required=True)
    for command_name, help_text in [
        ("card", "activate a start card on the empty workspace"),
        ("action", "run a named action from the desktop launcher"),
    ]:
        launch = sub.add_parser(command_name, help=help_text)
        launch.add_argument("label")
        launch.add_argument("app_name")
        launch.add_argument(
            "--close-package", metavar="APP_ID",
            help="close this package's only tab and verify that other windows stay open",
        )
        launch.add_argument(
            "--expect", action="append", default=[], metavar="NAME",
            help="an accessible name the app must expose after launch (repeatable)",
        )
    page = sub.add_parser(
        "page", help="open Browser, wait for the caller to type the printed address, require the page to load",
    )
    page.add_argument("--title", default=PAGE_TITLE)
    tab = sub.add_parser(
        "new-tab",
        help="open an app, print READY, and require that the Super+T pressed next opens it "
        "again as a desktop tab beside the first",
    )
    tab.add_argument("app_name")
    osk = sub.add_parser(
        "osk-search",
        help="tap the search field on a touchscreen; the on-screen keyboard must show and type into it",
    )
    osk.add_argument("fifo", type=Path, help="the touchscreen command FIFO input-hotplug-check.sh serves")
    args = parser.parse_args()
    for executable in ("busctl", "gdbus"):
        if not shutil.which(executable):
            print(f"AT-SPI external-client failed: required executable {executable} is unavailable", file=sys.stderr)
            return 2
    try:
        address = atspi_address()
        if args.command == "open":
            bus_name, pid = open_in_session(
                address, args.app_name, action=args.result, package=args.package,
            )
            print(f"{bus_name} {pid}")
            return 0
        if args.command == "close-window":
            close_package_window(AtspiClient(address, args.bus), args.app_id)
            return 0
        if args.command == "page":
            url = load_page(address, args.title)
            print(f"AT-SPI external client passed: Browser loaded {url} ({args.title!r})")
            return 0
        if args.command == "names":
            print("\n".join(app_names(address, args.bus)))
            return 0
        if args.command == "click":
            click_in_app(address, args.bus, args.name, args.timeout, focus_only=args.focus_only)
            return 0
        if args.command == "type":
            type_in_app(address, args.bus, args.text)
            return 0
        if args.command == "settings-device-code":
            print(settings_device_code(address))
            return 0
        if args.command == "settings-network":
            bus, pid = open_in_session(address, SETTINGS_APP_NAME)
            try:
                settings_network(AtspiClient(address, bus))
            finally:
                close_app(pid)
            return 0
        if args.command == "type-into":
            prepare_typing(address, args.app_name, args.create, args.state, args.field)
            return 0
        if args.command == "typed":
            check_typed(address, args.state, args.text, args.status, keep_open=args.keep_open)
            return 0
        if args.command == "reopen-history":
            reopen_history(address, args.app_name, args.package, args.expect_text)
            return 0
        if args.command == "described":
            check_described(address, args.state, args.name, args.description)
            return 0
        if args.command == "present":
            check_present(address, args.state, args.app_name, args.name)
            return 0
        if args.command == "osk-search":
            osk_search(address, args.fifo)
            return 0
        if args.command == "new-tab":
            new_tab(address, args.app_name)
            return 0
        if args.command in ("card", "action"):
            if args.command == "card":
                bus, pid = open_from_launchpad_card(address, args.label, args.app_name)
            else:
                bus, pid = open_in_session(address, args.app_name, action=args.label)
            client = AtspiClient(address, bus)
            try:
                check_launch(client, pid, args.app_name, tuple(args.expect))
            finally:
                if args.close_package:
                    close_package_window(client, args.close_package)
                else:
                    close_window(client, pid)
            print(f"AT-SPI external client passed: {args.command} {args.label!r} opened {args.app_name}")
            return 0
        scenarios = [s for s, _ in installed_scenarios(args.payload_root, args.runtime_root)]
        if args.command == "scenario":
            selected = next((s for s in scenarios if s.app_id == args.app_id), None)
            if selected is None:
                raise CheckError(
                    f"no installed [accessibility.atspi_acceptance] scenario for {args.app_id} "
                    f"under {args.payload_root}"
                )
            if not args.include_others:
                scenarios = [selected]
            else:
                scenarios.remove(selected)
                scenarios.insert(0, selected)
        network = args.command == "scenario" and args.settings_network
        if network and not any(s.app_id == SETTINGS_APP_ID for s in scenarios):
            raise CheckError("--settings-network requires the signed Settings scenario")
        for candidate in scenarios:
            exercise(candidate, address, check_network=network and candidate.app_id == SETTINGS_APP_ID)
    except CheckError as error:
        print(f"AT-SPI external-client failed: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
