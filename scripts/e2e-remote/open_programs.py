#!/usr/bin/env python3
"""One person's two Tilo boxes: one opens a legacy program of the other's and closes it again.

    scripts/e2e-remote/open_programs.py --work DIR --out DIR [--hold SECONDS]

What a person does, on real booted boxes (tools/ci/e2e-remote.sh remote-programs makes the host):

1. Box A is created from this tree's dev disk and joins the host's person as its session, then branched
   into box B, a second certified device of the same person (as run.py's E01-E03).
2. With Remote in front on A, its person saves B as one of their Tilo devices and asks Remote to
   read what only B has: its programs (the dev image installs glxgears) and the actions on its
   own hardware. Remote may do that only once the workspace lets it drive B, so before the grant
   the ask is refused and nothing opens on B.
3. The person lets Remote use B from A (the access root's `set-drive`, what Settings › Access
   writes), and asks again: B's programs and hardware actions come back.
4. Through that grant A runs one of B's hardware actions there (the display sheet or the power
   menu opens on B) and reads it on B's own screen.
5. Through that grant A opens glxgears on B: B starts it in a window of the person's workspace,
   shares the window, and A shows it. B's window bar says it was opened from A, with the way to
   close it, and B's session names A's device beside it.
6. A closes the window from here (the same device action B's own Close takes), then opens it
   again and closes it on B, with B's window bar's Close.

Every step is a result in report.json / report.md under --out; any failure fails the run.

What needs physical hardware, beyond these boxes: nothing this check touches; a real OpenGL
program of another device's window does its own rendering on that device.
"""

from __future__ import annotations

import argparse
import json
import sys
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

from run import Box, Failed, Result, Run, wait_until  # noqa: E402
from acceptance.vm import VmError, address, completed  # noqa: E402

REMOTE = "so.tilo.remote"
# The app a device's own offers and programs are actions of, as another of the person's devices
# reaches them (tilo_action_services::device_offers).
DEVICE_APP = "so.tilo.device"
OFFERS = f"{DEVICE_APP}/device#offers"
OPEN = f"{DEVICE_APP}/programs#open"
CLOSE = f"{DEVICE_APP}/programs#close"
# The one program this dev image installs that is no Tilo app (os/Containerfile.dev,
# os/dev-image/usr/share/applications): glxgears, an OpenGL X11 client.
GLXGEARS = "tilo-acceptance-glxgears.desktop"
GLXGEARS_NAME = "glxgears (acceptance)"
# A hardware action this check runs on B, chosen from what B offers, and the overlay it opens
# that B's own session reads: the display sheet, or the power menu. Each is an action on the
# device's own hardware, reached from A by the same grant.
HARDWARE = (
    ("session:displays", "open-sheet", "close-sheet", "displays"),
    ("desktop:power-menu", "open", "close", "power"),
)
# The device's window shares, which the session's services answer for.
SHARES = "session:window-share"
# What tilolang's `actions.call(address:, arguments:, device:)` sends: the action registry's own
# verb, which the app host turns into one own-device invocation.
ACTIONS_PROVIDER = "tilo.actions"
ACTIONS_RESOURCE = "tl:tilo.actions"
# How long a call that reaches the other box may take to end, and a program to show.
REACH_S = 120
OPEN_S = 240


class OpenRun(Run):
    def __init__(self, args):
        super().__init__(args)
        self.boxes = {letter: box for letter, box in self.boxes.items() if letter in "ab"}
        # The tab of the window Remote's last open showed on B, from its share there, and the
        # hardware action B offers that this check runs there: its resource, its open and close
        # steps, and the overlay it opens.
        self.window = ""
        self.hardware_action = None

    def report(self) -> bool:
        ok = super().report()
        text = (self.out / "report.md").read_text()
        self.write("report.md", text.replace("# e2e-remote:", "# e2e-remote-programs:", 1))
        return ok

    # -- the run ----------------------------------------------------------------------

    def main(self) -> int:
        a, b = self.boxes["a"], self.boxes["b"]

        # Nobody sits at the boxes: each running one is nudged every minute, as a hand on its
        # keyboard would, so none meets the idle lock.
        def nudge():
            while True:
                time.sleep(60)
                self.keep_awake(*(box for box in (a, b) if box.letter in self.running))

        threading.Thread(target=nudge, daemon=True).start()
        try:
            self.step("P01", "Box A boots this tree's dev disk, joins the host's person, and is their session",
                      lambda res: self.make_a(a, res))
            self.step("P02", "Box A is branched into box B, which A takes in; both on tilo-vm's network",
                      lambda res: self.branch(a, b, res), "P01")
            self.step("P03", "B is a new device of A's person: its own key, certified by the same root",
                      lambda res: self.same_person(a, b, res), "P02")
            self.step("P04", "Remote on A saves B as one of the person's Tilo devices",
                      lambda res: self.connect(a, b, res), "P03")
            self.step("P05", "Before the workspace lets it drive B, Remote opens nothing there: "
                             "no window shows on B and A is told why",
                      lambda res: self.refused_without_consent(a, b, res), "P04")
            self.step("P06", "A's person lets Remote use B from here, and B's programs and hardware "
                             "actions come back",
                      lambda res: self.consent(a, b, res), "P05")
            self.step("P07", "Through the grant A runs one of B's hardware actions there: its "
                             "display sheet or power menu opens on B, and closes again",
                      lambda res: self.hardware(a, b, res), "P06")
            self.step("P08", "Through the grant A opens glxgears on B: its window is shared back to "
                             "A, and B's bar says it was opened from A",
                      lambda res: self.open_program(a, b, res), "P06")
            self.step("P09", "A closes the window from here: B's share and window end",
                      lambda res: self.close_from_a(a, b, res), "P08")
            self.step("P10", "Opened again, then closed on B by its own bar's Close",
                      lambda res: self.close_from_b(a, b, res), "P09")
        finally:
            ok = self.report()
            if not ok:
                for box in (a, b):
                    if box.letter in self.running:
                        self.keep_logs(box)
            if self.args.hold:
                print(f"holding the boxes for {self.args.hold}s", flush=True)
                time.sleep(self.args.hold)
            for box in (a, b):
                try:
                    box.vm.vm_cmd("stop", box.name, timeout=300, check=False)
                except VmError:
                    pass
        return 0 if ok else 1

    # -- what the boxes show --------------------------------------------------------------

    @staticmethod
    def shell(box: Box) -> dict:
        dump = box.vm.state()
        return dump.get("state") or dump

    def sharing(self, box: Box) -> list[dict]:
        """What `box`'s session says of the windows it shares, by tab."""
        return (self.shell(box).get("sharing") or {}).get("sharing") or []

    def received(self, box: Box) -> list[dict]:
        """What `box`'s session received of other devices' shared windows, by tab."""
        return (self.shell(box).get("sharing") or {}).get("received") or []

    def windows(self, box: Box) -> list[dict]:
        return box.vm.windows()

    def says(self, box: Box, words: str) -> bool:
        """Whether assistive technology on `box` hears `words`: what the shell's own parts and
        every open app's window say."""
        try:
            answer = box.vm.raw({"op": "says", "text": words})
        except VmError:
            return False
        return bool((answer.get("answer") or {}).get("says"))

    def glxgears_windows(self, box: Box) -> list[dict]:
        """Every window `box`'s shell holds, by tab, to tell one that opened from one that did
        not."""
        return self.windows(box)

    def shown_tab(self, box: Box, tab) -> dict | None:
        return next((row for row in self.sharing(box) if str(row.get("tab")) == str(tab)), None)

    def pictured_on(self, box: Box, tab) -> bool:
        return any(str(row.get("tab")) == str(tab) and row.get("pictured") is True
                   for row in self.received(box))

    def tile_of(self, box: Box, tab) -> dict | None:
        """The tile the shell `box` holds in the tab `tab`, as its layout spells it."""
        for workspace in (self.shell(box).get("workspace_tree") or {}).get("workspaces") or []:
            for strip in workspace.get("strips") or []:
                for group in strip.get("window_groups") or []:
                    for held in group.get("tabs") or []:
                        if str(held.get("id")) == str(tab):
                            return held.get("tile")
        return None

    def hosted_tile(self, box: Box, tab) -> dict | None:
        """The tile of the tab `tab` when it shows a window that runs on another device."""
        tile = self.tile_of(box, tab)
        return tile if isinstance(tile, dict) and "HostedWindow" in tile else None

    def device_key(self, box: Box) -> str:
        key = (box.identity.get("this_device") or {}).get("device") or ""
        if not key:
            raise Failed(f"{box.name} has no device key: {box.identity}")
        return key

    def front(self, box: Box, app: str, res: Result, timeout: float = OPEN_S) -> None:
        """Bring `app` to the front on `box`, as the person opening it from the shell does."""
        res.facts.setdefault("opened", []).append(f"{box.letter}:{app}")

        def shown() -> bool:
            try:
                return any(w.get("app_id") == app and w.get("rect") for w in box.vm.windows())
            except VmError:
                return False

        if shown():
            return

        def opened() -> bool:
            try:
                box.vm.open(app)
                return True
            except VmError as exc:
                if "unknown_action" in str(exc):
                    return False
                raise

        if not wait_until(opened, 120, 2.0):
            raise Failed(f"{box.name} lists no app {app} to open")

        # An app the person has not opened here before may ask first, as their click answers.
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if shown():
                break
            try:
                names = [str(t.get("name")) for t in box.vm.targets()]
            except VmError:
                names = []
            for name in ("Allow", "Allow once"):
                if name in names:
                    box.vm.raw({"op": "click_named", "name": name})
                    break
            time.sleep(1)
        if not shown():
            raise Failed(f"{app} did not come to the front on {box.name}")
        time.sleep(1)

    def row(self, box: Box, action: str, query: str | None = None) -> dict | None:
        """The first listed row whose action is `action`, asking the session to narrow by the
        action's name (its `query`) unless told otherwise."""
        try:
            rows = self.rows(box, action if query is None else query)
        except VmError:
            return None
        return next((row for row in rows if address(row)[1] == action), None)

    def row_when(self, box: Box, action: str, query: str | None = None,
                 within: float = 120) -> dict:
        """The row whose action is `action`, waiting until the session lists it. `query` narrows
        what the session is asked for (an app's rows, say), then everything is read."""
        row = wait_until(lambda: self.row(box, action, query) or self.row(box, action, ""),
                         within, 1.0)
        if row is None:
            raise Failed(f"{box.name} lists no {action} action")
        return row

    def row_at(self, box: Box, resource: str, action: str) -> dict:
        def found():
            for query in (action, ""):
                try:
                    rows = self.rows(box, query)
                except VmError:
                    continue
                for row in rows:
                    if address(row) == (resource, action):
                        return row
            return None

        row = wait_until(found, 60, 1.0)
        if row is None:
            raise Failed(f"{box.name} lists no {resource}#{action}")
        return row

    # -- calls that reach the other box ---------------------------------------------------

    def end(self, box: Box, asked, wait_s: float) -> object:
        """Follow `asked`, an invocation this session admitted, until it ended or `wait_s`."""
        deadline = time.monotonic() + wait_s
        while isinstance(asked.status, str) and time.monotonic() < deadline:
            asked = box.vm.observe(asked.invocation,
                                   wait_ms=min(int((deadline - time.monotonic()) * 1000), 30_000))
        if not isinstance(asked.status, dict) or "Completed" not in asked.status:
            raise Failed(f"the call did not end: {asked.status!r}")
        return completed(asked.status).get("value")

    def device_call(self, a: Box, device: str, target: str, args: dict | None = None,
                    wait_s: float = REACH_S):
        """The call tilolang's `actions.call(device:)` makes: `target`, an address on the device
        `device`, asked from `a` as its person. Answers the other device's output value: the
        registry answers with the invocation's record, whose `output` is what the action answered."""
        asked = a.vm.invoke(ACTIONS_PROVIDER, ACTIONS_RESOURCE, "call",
                            {"address": target, "arguments": args or {}, "device": device},
                            wait_ms=20_000)
        record = self.end(a, asked, wait_s)
        if isinstance(record, dict) and "status" in record:
            if record.get("status") != "ended":
                raise Failed(f"{target} on the other device did not end: {record}")
            return record.get("output")
        return record

    # -- Remote's own actions -------------------------------------------------------------

    def connect(self, a: Box, b: Box, res: Result) -> None:
        """Remote's person saves B as a Tilo device: its `add_connection`, the form's Save."""
        self.front(a, REMOTE, res)
        key = self.device_key(b)
        label = (b.identity.get("this_device") or {}).get("label") or "Laptop"
        row = self.row_when(a, "add_connection", REMOTE)
        res.facts["command"] = (row.get("action") or {}).get("address")
        answer = a.vm.invoke_row(row, {"name": label, "host": key, "kind": "tilo"},
                                 confirmed=True, wait_ms=30_000)
        res.facts["added"] = str(answer.status)[:600]
        if not isinstance(answer.status, dict) or "Completed" not in answer.status:
            raise Failed(f"Remote did not save B as a device: {answer.status!r}")
        # What Remote asks now is on that connection.
        row = self.row_when(a, "open_on_device", REMOTE)
        res.facts["open_row"] = (row.get("action") or {}).get("address")

    def asks_to_open(self, a: Box, label: str = GLXGEARS_NAME) -> object:
        row = self.row_when(a, "open_on_device", REMOTE)
        return a.vm.invoke_row(row, {"program": GLXGEARS, "label": label},
                               confirmed=True, wait_ms=20_000)

    def refused_without_consent(self, a: Box, b: Box, res: Result) -> None:
        """Nobody has let Remote use B yet: its ask is refused, A is told why, and B opens no
        window."""
        before = {str(w.get("tab")) for w in self.glxgears_windows(b)}
        res.facts["asked"] = str(self.asks_to_open(a).status)[:600]
        # A refusal answers at once; a launch that were let through would show within seconds.
        landed = wait_until(lambda: ({str(w.get("tab")) for w in self.glxgears_windows(b)}
                                     - before) or None, 20, 1.0)
        res.facts["opened_anyway"] = landed
        if landed:
            raise Failed(f"a window opened on B although nothing let Remote use B: {landed}")
        if any(GLXGEARS in json.dumps(row) for row in self.sharing(b)):
            raise Failed("B shares a glxgears window although nothing let Remote use B")
        # What A's person is told: the grant they would have to give, in the words they would
        # find in Settings › Access.
        told = wait_until(lambda: self.says(a, "Settings › Access") or self.says(a, "allow it"),
                          20, 1.0)
        said = a.vm.exec('grep -aF "Settings › Access" '
                         '"$HOME/.local/state/tilo/session-logs/latest.log" | tail -n 5',
                         timeout=60, check=False)
        res.facts["told_on_a"] = bool(told)
        res.facts["said_on_a"] = said[-800:]
        if not told and not said.strip():
            raise Failed("A was not told why Remote opened nothing on B")
        a.vm.shot(self.out / "P05-refused-on-a.png")
        b.vm.shot(self.out / "P05-nothing-on-b.png")

    def consent(self, a: Box, b: Box, res: Result) -> None:
        """A's person lets Remote use B from here (the access root's `set-drive`), then asks
        Remote what B has: its programs, glxgears among them, and its hardware actions."""
        key = self.device_key(b)
        workspace = self.front_workspace(a)
        row = self.row_when(a, "set-drive", "access", within=60)
        answer = a.vm.invoke_row(row, {"workspace": workspace, "app": REMOTE, "device": key,
                                       "kinds": "all", "allowed": True},
                                 confirmed=True, wait_ms=30_000)
        res.facts["grant"] = str(answer.status)[:600]
        if not isinstance(answer.status, dict) or "Completed" not in answer.status:
            raise Failed(f"the workspace did not take the grant: {answer.status!r}")
        res.facts["workspace"] = workspace
        a.vm.shot(self.out / "P06-consent-on-a.png")

        offers = self.device_call(a, key, OFFERS)
        res.facts["offers"] = json.dumps(offers, ensure_ascii=False)[:1500] if offers else None
        if not isinstance(offers, dict):
            raise Failed(f"B answered no offers: {offers!r}")
        programs = [p.get("program_id") for p in offers.get("programs") or []]
        actions = [f"{a.get('resource')}#{a.get('step')}"
                   for a in offers.get("actions") or []]
        res.facts["programs"] = programs
        res.facts["hardware"] = actions
        if GLXGEARS not in programs:
            raise Failed(f"B does not list glxgears among its programs: {programs}")
        self.hardware_action = next(
            (choice for choice in HARDWARE if f"{choice[0]}#{choice[1]}" in actions), None)
        if self.hardware_action is None:
            raise Failed(f"B lists no hardware action this check can run: {actions}")

    def front_workspace(self, a: Box) -> str:
        """The workspace in front on A, by its id: what the grant and the window's share name."""
        state = self.shell(a)
        tree = state.get("workspace_tree") or {}
        found = tree.get("active") or next(
            (held.get("workspace") for held in state.get("held_workspaces") or []
             if held.get("workspace")), None)
        if not found:
            raise Failed(f"A holds no workspace to work in: {json.dumps(tree)[:500]}")
        return str(found)

    def hardware(self, a: Box, b: Box, res: Result) -> None:
        """A runs one of B's hardware actions there, and reads it on B's own screen."""
        key = self.device_key(b)
        resource, opening, closing, part = self.hardware_action
        res.facts["ran"] = f"{resource}#{opening}"
        self.device_call(a, key, f"so.tilo.device/{resource}#{opening}")
        opened = wait_until(lambda: self.overlay(b, part), 30, 1.0)
        res.facts["opened"] = json.dumps(self.overlays(b), ensure_ascii=False)[:400]
        if not opened:
            raise Failed(f"B's {part} did not open when A ran that action there: "
                         f"{self.overlays(b)}")
        b.vm.shot(self.out / f"P07-{part}-on-b.png")
        self.device_call(a, key, f"so.tilo.device/{resource}#{closing}")
        if not wait_until(lambda: not self.overlay(b, part), 30, 1.0):
            raise Failed(f"B's {part} did not close again: {self.overlays(b)}")

    def overlays(self, b: Box) -> dict:
        return (self.shell(b).get("chrome") or {}).get("overlays") or {}

    def overlay(self, b: Box, part: str) -> bool:
        return bool(self.overlays(b).get(part))

    def open_program(self, a: Box, b: Box, res: Result) -> None:
        """Remote opens glxgears on B (through the grant): B shows it, shares it, A watches it,
        and B's bar says it was opened from A."""
        self.front(a, REMOTE, res)
        before = {str(row.get("tab")) for row in self.sharing(b)}
        res.facts["asked"] = str(self.asks_to_open(a).status)[:600]

        # B starts the program and shares the window: a share B's session did not have before.
        def shown():
            return next((row for row in self.sharing(b)
                         if str(row.get("tab")) not in before), None)

        row = wait_until(shown, OPEN_S, 2.0)
        res.facts["share_on_b"] = json.dumps(row, ensure_ascii=False)[:800] if row else None
        if not row:
            raise Failed(f"B shares no window after Remote opened a program: "
                         f"{json.dumps(self.sharing(b))[:900]}")
        tab = str(row.get("tab"))
        self.window = tab
        # B names the device that opened it, with the way to close it.
        if not row.get("opened_from"):
            raise Failed(f"B's share does not say which device opened it: {row}")
        res.facts["opened_from"] = row.get("opened_from")
        b.vm.shot(self.out / "P08-opened-on-b.png")

        # The window reaches A's shell: its pictures arrive, in a tab the shell holds as a
        # window that runs on B.
        pictured = wait_until(lambda: self.pictured_on(a, tab) or None, REACH_S, 2.0)
        res.facts["received_on_a"] = json.dumps(self.received(a), ensure_ascii=False)[:900]
        if not pictured:
            raise Failed("the window B shares did not reach A's shell")
        tile = wait_until(lambda: self.hosted_tile(a, tab) or None, REACH_S, 2.0)
        res.facts["tile_on_a"] = json.dumps(tile, ensure_ascii=False)[:600] if tile else None
        if not tile:
            raise Failed(f"A's shell holds no tab for B's opened program: "
                         f"{json.dumps(self.shell(a).get('workspace_tree'))[:900]}")
        a.vm.shot(self.out / "P08-window-on-a.png")

    def close_from_a(self, a: Box, b: Box, res: Result) -> None:
        """A closes the window from here: the same device action B's own Close takes."""
        tab = self.window
        self.device_call(a, self.device_key(b), CLOSE, {"window": tab})
        gone = wait_until(lambda: self.shown_tab(b, tab) is None, 30, 1.0)
        res.facts["shares_on_b"] = json.dumps(self.sharing(b), ensure_ascii=False)[:500]
        if not gone:
            raise Failed(f"B still shares the window A closed: {self.shown_tab(b, tab)}")
        if not wait_until(lambda: not [w for w in self.windows(b) if str(w.get("tab")) == tab],
                          30, 1.0):
            raise Failed(f"B still shows the window A closed: {self.windows(b)}")
        if not wait_until(lambda: not self.pictured_on(a, tab), 30, 1.0):
            raise Failed("A still shows the window B closed")
        a.vm.shot(self.out / "P09-closed-from-a-on-a.png")
        b.vm.shot(self.out / "P09-closed-from-a-on-b.png")

    def close_from_b(self, a: Box, b: Box, res: Result) -> None:
        """Opened again, then closed on B by its own window bar's Close (the shares' `close`)."""
        key = self.device_key(b)
        opened = self.device_call(a, key, OPEN, {"program": GLXGEARS}, wait_s=OPEN_S)
        res.facts["opened_again"] = json.dumps(opened, ensure_ascii=False)[:400]
        tab = str((opened or {}).get("window") or "") if isinstance(opened, dict) else ""
        if not tab:
            raise Failed(f"the second open answered no window: {opened!r}")
        self.window = tab
        if not wait_until(lambda: self.shown_tab(b, tab) is not None, REACH_S, 1.0):
            raise Failed(f"B shares no window after the second open: {self.sharing(b)}")
        row = self.row_at(b, SHARES, "close")
        res.facts["close_row"] = (row.get("action") or {}).get("address")
        b.vm.invoke_row(row, {"tab": tab})
        if not wait_until(lambda: self.shown_tab(b, tab) is None, 30, 1.0):
            raise Failed(f"B still shares the window its own Close closed: {self.shown_tab(b, tab)}")
        if not wait_until(lambda: not [w for w in self.windows(b) if str(w.get("tab")) == tab],
                          30, 1.0):
            raise Failed(f"B still shows the window its own Close closed: {self.windows(b)}")
        a.vm.shot(self.out / "P10-closed-from-b-on-a.png")
        b.vm.shot(self.out / "P10-closed-from-b-on-b.png")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__,
                                 formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--work", type=Path, required=True, help="where box-a.qcow2 is")
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--commit", default="unknown")
    ap.add_argument("--tilo-vm", default="tilo-vm")
    ap.add_argument("--hold", type=int, default=0, help="keep the boxes up this long after the run")
    return OpenRun(ap.parse_args()).main()


if __name__ == "__main__":
    sys.exit(main())
