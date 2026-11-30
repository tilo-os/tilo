#!/usr/bin/env python3
"""One person's two Tilo boxes lend each other a camera, a microphone, a scanner and a game
controller over the live link between them.

    scripts/e2e-remote/remote_use.py --work DIR --out DIR [--hold SECONDS]

What a person does, on real booted boxes (tools/ci/e2e-remote.sh remote-use makes the host):

1. Box A is created from this tree's dev disk and joins the host's person as its session, then branched
   into box B, a second certified device of the same person (as run.py's E01-E03).
2. Both boxes have the virtual camera "Tilo Remote Camera" the image creates at boot.
3. The boxes get what a desk has: B a camera (a v4l2loopback device fed GStreamer's test
   pattern), a microphone (a PipeWire source playing a 440 Hz tone) and a scanner (SANE's `test`
   backend); A a USB game pad (a uinput pad whose button a hand keeps pressing). A box's
   account owns a seat of its own, so the nodes that a single-seat computer gives its person
   through udev's `uaccess` are given to the account here.
4. A's person, with Notes in front, asks for B's camera through the shell's devices action;
   B's person is asked on B's shell and says "Don't allow": A's virtual camera stays dark.
5. Asked again, B's person says "Allow": A's virtual camera shows B's test pattern.
6. A's person brings another app to the front: the use ends and A's virtual camera goes dark.
7. A asks for B's scanner; B's person allows it: B scans and the page lands in A's
   Documents/Scans as a PNG.
8. A asks for B's microphone; B's person allows it: A's virtual microphone carries B's tone.
9. B's person turns off realtime sessions in Settings: the microphone use ends on A. They turn
   it on again.
10. A sends its game pad to B, where B's person has Notes in front and allows it: B's virtual pad
    gives the button presses made on A.
11. B's person brings another app to the front: B's virtual pad is unplugged.
12. B's person turns off game controllers in Settings: A's pad sent again reaches nothing on B,
    and nobody is asked there.

Every step is a result in report.json / report.md under --out; any failure fails the run.

What needs physical hardware, beyond these boxes: a real webcam (UVC formats, its frame rate
under load), a real microphone and its latency, a scanner with a document feeder up to the
1024-page / 64 MiB bound, and a real controller's rumble and hot-plug; and an app consuming the
virtual camera and microphone (a call in the Browser) on a machine with a GPU.
"""

from __future__ import annotations

import argparse
import base64
import json
import shlex
import sys
import threading
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

from run import (FIND_S, Box, Failed, Result, Run, first_json,  # noqa: E402
                 wait_until)
from acceptance.vm import VmError, address  # noqa: E402

GUEST = HERE / "guest"
GUEST_ROOT = "/run/e2e-remote"
NOTES = "so.tilo.notes"
TERMINAL = "so.tilo.terminal"
SETTINGS = "so.tilo.settings"
# The sheet B's person answers (crates/desktop/session/locales/en-US.ftl, session-remote-ask-*).
ALLOW = "Allow"
DONT_ALLOW = "Don't allow"
# The pad A's hand holds, and the one a granted lease plugs in on B (os-actions).
PAD = "E2E Pad"
FORWARDED_PAD = "Tilo Forwarded Gamepad"
# What B's test camera is called, and where it is.
TEST_CAMERA = "E2E-Test-Camera"
TEST_CAMERA_NODE = "/dev/video43"
VIRTUAL_CAMERA = "/dev/video42"
VIRTUAL_MICROPHONE = "Tilo remote microphone"
# How long a granted use may take to reach the asking box.
REACH_S = 60


class UseRun(Run):
    def __init__(self, args):
        super().__init__(args)
        self.boxes = {letter: box for letter, box in self.boxes.items() if letter in "ab"}

    def report(self) -> bool:
        ok = super().report()
        text = (self.out / "report.md").read_text()
        self.write("report.md", text.replace("# e2e-remote:", "# e2e-remote-use:", 1))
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
            self.step("U01", "Box A boots this tree's dev disk, joins the host's person, and is their session",
                      lambda res: self.make_a(a, res))
            self.step("U02", "Box A is branched into box B, which A takes in; both on tilo-vm's network",
                      lambda res: self.branch(a, b, res), "U01")
            self.step("U03", "B is a new device of A's person: its own key, certified by the same root",
                      lambda res: self.same_person(a, b, res), "U02")
            self.step("U04", "Both boxes have the virtual camera \"Tilo Remote Camera\" from boot",
                      lambda res: self.boot_camera(a, b, res), "U02")
            self.step("U05c", "B has a camera: a loopback device fed GStreamer's test pattern",
                      lambda res: self.camera_desk(a, b, res), "U04")
            self.step("U05s", "B has a scanner: SANE's test backend",
                      lambda res: self.scanner_desk(b, res), "U02")
            self.step("U05m", "B has a microphone: a PipeWire source playing a 440 Hz tone",
                      lambda res: self.microphone_desk(a, b, res), "U02")
            self.step("U05p", "A has a game pad: a uinput USB pad udev takes for a joystick",
                      lambda res: self.pad_desk(a, b, res), "U02")
            self.step("U06", "B's person declines A's ask for B's camera: A's virtual camera stays dark",
                      lambda res: self.camera_declined(a, b, res), "U03", "U05c")
            self.step("U07", "B's person allows it: A's virtual camera shows B's test pattern",
                      lambda res: self.camera_allowed(a, b, res), "U03", "U05c")
            self.step("U08", "Another app in front on A ends the use: A's virtual camera goes dark",
                      lambda res: self.camera_front_left(a, res), "U07")
            self.step("U09", "B scans for A: the page lands in A's Documents/Scans as a PNG",
                      lambda res: self.scanner(a, b, res), "U03", "U05s")
            self.step("U10", "A's virtual microphone carries the tone B's microphone hears",
                      lambda res: self.microphone(a, b, res), "U03", "U05m")
            self.step("U11", "B's person turns realtime sessions off: the microphone use ends on A",
                      lambda res: self.realtime_off(a, b, res), "U10")
            self.step("U12", "A's pad, sent to B with Notes in front there, plays B's virtual pad",
                      lambda res: self.controller(a, b, res), "U03", "U05p")
            self.step("U13", "Another app in front on B unplugs B's virtual pad",
                      lambda res: self.pad_front_left(b, res), "U12")
            self.step("U14", "With game controllers off on B, A's pad reaches nothing there and "
                             "nobody is asked",
                      lambda res: self.controllers_off(a, b, res), "U12")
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

    # -- the boxes' hardware --------------------------------------------------------------

    def put_root(self, box: Box, name: str) -> str:
        """Copy the guest helper `name` to a directory of the box every user may read."""
        blob = base64.b64encode((GUEST / name).read_bytes()).decode()
        path = f"{GUEST_ROOT}/{name}"
        box.vm.root_exec(f"mkdir -p {GUEST_ROOT} && chmod 0755 {GUEST_ROOT} && "
                         f"echo {blob} | base64 -d > {path} && chmod 0755 {path}", timeout=60)
        return path

    def give(self, box: Box, node: str) -> str:
        """Give `box`'s account `node`, as `uaccess` gives a single seat's person."""
        uid = box.vm.account_uid()
        return box.vm.root_exec(f"setfacl -m u:{uid}:rw {node} || chmod 0666 {node}; "
                                f"getfacl -p {node} 2>/dev/null || ls -l {node}", timeout=60)

    def boot_camera(self, a: Box, b: Box, res: Result) -> None:
        for box in (a, b):
            said = box.vm.root_exec(
                "for n in /sys/class/video4linux/video*; do printf '%s %s\\n' \"${n##*/}\" "
                "\"$(cat $n/name)\"; done; modinfo -F signer v4l2loopback; "
                f"v4l2-ctl --device {VIRTUAL_CAMERA} --info | head -n 12", timeout=60, check=False)
            res.facts[f"camera_{box.letter}"] = said
            if "video42 Tilo Remote Camera" not in said:
                raise Failed(f"{box.name} has no Tilo Remote Camera at {VIRTUAL_CAMERA}: {said!r}")

    def camera_desk(self, a: Box, b: Box, res: Result) -> None:
        self.put_root(a, "heard.py")
        # B's camera: the loopback module again, with one device that is a camera here, fed the
        # test pattern; the virtual camera B would show another device's in is not needed on B.
        res.facts["camera"] = b.vm.root_exec(
            "for i in 1 2 3 4 5 6 7 8 9 10; do modprobe -r v4l2loopback && break; sleep 1; done; "
            f"modprobe v4l2loopback devices=1 video_nr=43 card_label={TEST_CAMERA} exclusive_caps=1 && "
            "systemd-run --unit e2e-camera --collect gst-launch-1.0 -q videotestsrc is-live=true "
            "pattern=smpte ! video/x-raw,format=YUY2,width=640,height=480,framerate=15/1 ! "
            f"v4l2sink device={TEST_CAMERA_NODE} && sleep 2 && systemctl is-active e2e-camera && "
            "cat /sys/class/video4linux/video43/name", timeout=120)
        if TEST_CAMERA not in res.facts["camera"]:
            raise Failed(f"B's test camera did not come up: {res.facts['camera']!r}")
        res.facts["camera_access"] = self.give(b, TEST_CAMERA_NODE)
        res.facts["virtual_camera_access"] = self.give(a, VIRTUAL_CAMERA)

    def scanner_desk(self, b: Box, res: Result) -> None:
        # B's scanner: SANE's test backend, which scans a test page.
        b.vm.root_exec("mkdir -p /etc/sane.d/dll.d && echo test > /etc/sane.d/dll.d/e2e-test",
                       timeout=60)
        res.facts["scanners"] = b.vm.exec("scanimage -L 2>&1", timeout=90, check=False)
        if "test:0" not in res.facts["scanners"]:
            raise Failed(f"B's person sees no test scanner: {res.facts['scanners']!r}")

    def microphone_desk(self, a: Box, b: Box, res: Result) -> None:
        self.put_root(a, "heard.py")
        # B's microphone: a PipeWire source playing the tone, the default source there.
        b.vm.write_home_file(".cache/e2e-remote/tone.py", (GUEST / "tone.py").read_bytes())
        mic = (
            "pw-loopback --capture-props='{ node.name=\"e2e.mic-in\" media.class=\"Audio/Sink\" }' "
            "--playback-props='{ node.name=\"e2e.mic\" node.description=\"E2E microphone\" "
            "media.class=\"Audio/Source\" }'")
        tone = ("python3 \"$HOME/.cache/e2e-remote/tone.py\" | pw-cat --playback --target e2e.mic-in "
                "--format s16 --rate 48000 --channels 1 -")
        res.facts["microphone"] = b.vm.exec(
            f"systemd-run --user --collect --unit e2e-mic sh -c {shlex.quote(mic)} && sleep 2 && "
            f"systemd-run --user --collect --unit e2e-tone sh -c {shlex.quote(tone)} && sleep 2 && "
            "id=$(pw-dump | python3 -c 'import json,sys; print(next(o[\"id\"] for o in json.load(sys.stdin) "
            "if ((o.get(\"info\") or {}).get(\"props\") or {}).get(\"node.name\") == \"e2e.mic\"))') && "
            "wpctl set-default \"$id\" && wpctl inspect @DEFAULT_AUDIO_SOURCE@ | head -n 8",
            timeout=90, check=False)
        if "e2e.mic" not in res.facts["microphone"]:
            raise Failed(f"B's microphone did not come up: {res.facts['microphone']!r}")

    def pad_desk(self, a: Box, b: Box, res: Result) -> None:
        self.put_root(b, "heard.py")
        # B's virtual pad is the session's, on /dev/uinput.
        res.facts["uinput_access"] = self.give(b, "/dev/uinput")
        # A's game pad, plugged in by root as a USB pad is, and given to A's person.
        pad = self.put_root(a, "pad.py")
        a.vm.root_exec(f"systemd-run --unit e2e-pad --collect python3 {pad} {shlex.quote(PAD)}",
                       timeout=60)

        def plugged() -> str | None:
            said = a.vm.root_exec(f"grep -l '^{PAD}$' /sys/class/input/event*/device/name",
                                  timeout=30, check=False).strip()
            return said or None

        found = wait_until(plugged, 30, 1.0)
        if not found:
            raise Failed("A's game pad was not plugged in")
        event = found.split("/")[4]
        res.facts["pad"] = a.vm.root_exec(
            f"udevadm info /dev/input/{event} | grep -E 'ID_INPUT|DEVNAME'", timeout=30, check=False)
        if "ID_INPUT_JOYSTICK=1" not in res.facts["pad"]:
            raise Failed(f"udev does not take A's pad for a game controller: {res.facts['pad']!r}")
        res.facts["pad_access"] = self.give(a, f"/dev/input/{event}")

    # -- asking and answering ---------------------------------------------------------------

    def device_key(self, box: Box) -> str:
        key = (box.identity.get("this_device") or {}).get("device") or ""
        if not key:
            raise Failed(f"{box.name} has no device key: {box.identity}")
        return key

    def front(self, box: Box, app: str, res: Result) -> None:
        """Bring `app` to the front on `box`, as the person opening it from the shell does."""
        res.facts.setdefault("opened", []).append(f"{box.letter}:{app}")
        box.vm.open(app)

        def shown() -> bool:
            try:
                return any(w.get("app_id") == app and w.get("rect") for w in box.vm.windows())
            except VmError:
                return False

        if not wait_until(shown, 60, 1.0):
            raise Failed(f"{app} did not come to the front on {box.name}")
        time.sleep(2)

    def ask(self, a: Box, b: Box, kind: str, res: Result) -> None:
        """A's person asks for B's `kind` (or sends A's controller) with the shell's devices
        action, the one its Devices menu invokes."""
        row = self.find_row(a, "use-remote", kind) or self.find_row(a, "use-remote")
        if row is None:
            raise Failed(f"{a.name} lists no use-remote action")
        res.facts.setdefault("asked", []).append(
            {"kind": kind, "row": address(row),
             "invoked": str(a.vm.invoke_row(row, {"device": self.device_key(b), "kind": kind},
                                            wait_ms=10_000))})

    def sheet(self, box: Box) -> list[str]:
        try:
            return [str(t.get("name")) for t in box.vm.targets()
                    if t.get("name") in (ALLOW, DONT_ALLOW)]
        except VmError:
            return []

    def answer(self, box: Box, choice: str, res: Result, within: float = FIND_S) -> None:
        """`box`'s person answers the question on their shell with `choice`, as their click
        would."""
        if not wait_until(lambda: choice in self.sheet(box), within, 1.0):
            self.write(f"targets-{box.letter}-{int(time.time())}.json", box.vm.targets())
            raise Failed(f"{box.name} never asked its person (no {choice!r} within {within:.0f}s)")
        box.vm.shot(self.out / f"asked-{box.letter}-{int(time.time())}.png")
        box.vm.raw({"op": "click_named", "name": choice})
        res.facts.setdefault("answered", []).append(f"{box.letter}:{choice}")
        wait_until(lambda: not self.sheet(box), 20, 0.5)

    # -- what each box gives ---------------------------------------------------------------

    def frame(self, a: Box, keep: str | None = None) -> dict:
        """One frame of A's virtual camera, as an app reading it gets it."""
        said = a.vm.root_exec(
            f"rm -f {GUEST_ROOT}/frame-*; timeout 20 gst-launch-1.0 -q v4l2src device={VIRTUAL_CAMERA} "
            "num-buffers=4 ! videoconvert ! videoscale ! video/x-raw,format=GRAY8,width=320,height=180 ! "
            f"multifilesink location={GUEST_ROOT}/frame-%d.gray >/dev/null 2>&1; "
            f"python3 {GUEST_ROOT}/heard.py frame {GUEST_ROOT}/frame-3.gray 320 180 2>/dev/null "
            "|| echo '{\"bytes\": 0, \"distinct\": 0, \"spread\": 0}'", timeout=60, check=False)
        seen = first_json(said) or {}
        if keep and seen.get("bytes"):
            png = a.vm.root_exec(
                f"timeout 20 gst-launch-1.0 -q v4l2src device={VIRTUAL_CAMERA} num-buffers=1 ! "
                f"videoconvert ! pngenc ! filesink location={GUEST_ROOT}/frame.png >/dev/null 2>&1; "
                f"base64 -w0 {GUEST_ROOT}/frame.png", timeout=60, check=False).strip()
            if png:
                (self.out / keep).write_bytes(base64.b64decode(png))
        return seen

    @staticmethod
    def lit(seen: dict) -> bool:
        """Whether a frame shows a picture: the test pattern's bars, not one flat colour."""
        return seen.get("bytes", 0) >= 320 * 180 and seen.get("distinct", 0) >= 4

    def camera_declined(self, a: Box, b: Box, res: Result) -> None:
        self.front(a, NOTES, res)
        self.ask(a, b, "camera", res)
        self.answer(b, DONT_ALLOW, res)
        time.sleep(8)
        seen = self.frame(a)
        res.facts["frame"] = seen
        if self.lit(seen):
            raise Failed(f"A's virtual camera shows a picture after B declined: {seen}")

    def camera_allowed(self, a: Box, b: Box, res: Result) -> None:
        self.front(a, NOTES, res)
        self.ask(a, b, "camera", res)
        self.answer(b, ALLOW, res)
        seen = wait_until(lambda: (lambda s: s if self.lit(s) else None)(self.frame(a)), REACH_S, 2.0)
        res.facts["frame"] = seen or self.frame(a)
        if not seen:
            raise Failed(f"A's virtual camera shows no picture from B: {res.facts['frame']}")
        self.frame(a, keep="camera-a.png")
        b.vm.shot(self.out / "lent-b.png")
        a.vm.shot(self.out / "using-a.png")

    def camera_front_left(self, a: Box, res: Result) -> None:
        self.front(a, TERMINAL, res)
        dark = wait_until(lambda: not self.lit(self.frame(a)), 30, 2.0)
        res.facts["frame"] = self.frame(a)
        if not dark:
            raise Failed(f"A's virtual camera still shows B's picture with Notes behind: "
                         f"{res.facts['frame']}")

    def scans(self, a: Box) -> list[str]:
        said = a.vm.exec('for f in "$HOME"/Documents/Scans/*; do [ -f "$f" ] && '
                         'printf "%s %s\\n" "$(head -c 4 "$f" | od -An -tx1 | tr -d " ")" "$f"; done',
                         timeout=60, check=False)
        return [line for line in said.splitlines() if line.strip()]

    def scanner(self, a: Box, b: Box, res: Result) -> None:
        before = self.scans(a)
        self.front(a, NOTES, res)
        self.ask(a, b, "scanner", res)
        self.answer(b, ALLOW, res)
        landed = wait_until(lambda: [s for s in self.scans(a) if s not in before] or None,
                            REACH_S * 2, 3.0)
        res.facts["scans"] = landed or self.scans(a)
        if not landed:
            raise Failed(f"no scanned page from B reached A's Documents/Scans: {res.facts['scans']}")
        if not all(line.startswith("89504e47") for line in landed):
            raise Failed(f"what landed is no PNG: {landed}")

    def heard(self, a: Box) -> dict:
        said = a.vm.exec(
            "node=$(pw-dump | python3 -c 'import json,sys; print(next((o[\"info\"][\"props\"][\"node.name\"] "
            "for o in json.load(sys.stdin) if ((o.get(\"info\") or {}).get(\"props\") or {})"
            f".get(\"node.description\") == \"{VIRTUAL_MICROPHONE}\"), \"\"))'); "
            "[ -n \"$node\" ] || { echo '{\"node\": null, \"samples\": 0, \"rms\": 0}'; exit 0; }; "
            "f=\"$XDG_RUNTIME_DIR/e2e-mic.raw\"; timeout 4 pw-record --target \"$node\" --format s16 "
            "--rate 48000 --channels 1 - > \"$f\" 2>/dev/null; "
            f"python3 {GUEST_ROOT}/heard.py sound \"$f\"", timeout=60, check=False)
        return first_json(said) or {"node": None, "samples": 0, "rms": 0}

    def microphone(self, a: Box, b: Box, res: Result) -> None:
        self.front(a, NOTES, res)
        self.ask(a, b, "microphone", res)
        self.answer(b, ALLOW, res)
        heard = wait_until(lambda: (lambda h: h if h.get("rms", 0) > 1000 else None)(self.heard(a)),
                           REACH_S, 2.0)
        res.facts["heard"] = heard or self.heard(a)
        if not heard:
            raise Failed(f"A's virtual microphone carries no tone from B: {res.facts['heard']}")

    def settings_switch(self, box: Box, capability: str, on: bool, res: Result) -> None:
        """`box`'s person flips one Continuity switch in Settings (settings.continuity's
        allow-capability, what its switch invokes)."""
        row = self.find_row(box, "allow-capability", "continuity")
        if row is None:
            self.front(box, SETTINGS, res)
            row = wait_until(lambda: self.find_row(box, "allow-capability", "continuity")
                             or self.find_row(box, "allow-capability"), 30, 2.0)
        if row is None:
            raise Failed(f"{box.name} lists no allow-capability action")
        res.facts.setdefault("switched", []).append(
            {"box": box.letter, capability: on,
             "invoked": str(box.vm.invoke_row(row, {"capability": capability, "on": on},
                                              wait_ms=10_000))})

    def realtime_off(self, a: Box, b: Box, res: Result) -> None:
        self.settings_switch(b, "realtime_sessions", False, res)
        try:
            quiet = wait_until(lambda: self.heard(a).get("node") is None, 30, 2.0)
            res.facts["heard"] = self.heard(a)
            if not quiet:
                raise Failed(f"A's virtual microphone is still there with realtime sessions off "
                             f"on B: {res.facts['heard']}")
        finally:
            self.settings_switch(b, "realtime_sessions", True, res)

    def pad_heard(self, b: Box, seconds: float = 4) -> dict:
        said = b.vm.root_exec(f"python3 {GUEST_ROOT}/heard.py pad {shlex.quote(FORWARDED_PAD)} "
                              f"{seconds}", timeout=60, check=False)
        return first_json(said) or {"node": None, "buttons": 0, "axes": 0}

    def controller(self, a: Box, b: Box, res: Result) -> None:
        self.front(b, NOTES, res)
        self.ask(a, b, "controller", res)
        self.answer(b, ALLOW, res)
        heard = wait_until(lambda: (lambda h: h if h.get("buttons", 0) > 0 else None)(self.pad_heard(b)),
                           REACH_S, 1.0)
        res.facts["pad"] = heard or self.pad_heard(b)
        if not heard:
            raise Failed(f"B's virtual pad gives none of A's presses: {res.facts['pad']}")

    def pad_front_left(self, b: Box, res: Result) -> None:
        self.front(b, TERMINAL, res)
        gone = wait_until(lambda: self.pad_heard(b, 1).get("node") is None, 30, 2.0)
        res.facts["pad"] = self.pad_heard(b, 1)
        if not gone:
            raise Failed(f"B's virtual pad is still plugged in with Notes behind: {res.facts['pad']}")

    def controllers_off(self, a: Box, b: Box, res: Result) -> None:
        self.settings_switch(b, "typed_gamepad", False, res)
        try:
            self.front(b, NOTES, res)
            self.ask(a, b, "controller", res)
            asked = wait_until(lambda: self.sheet(b) or None, 20, 1.0)
            res.facts["sheet"] = asked
            res.facts["pad"] = self.pad_heard(b, 2)
            if asked:
                raise Failed(f"B's person was asked with game controllers off: {asked}")
            if res.facts["pad"].get("node"):
                raise Failed(f"a virtual pad was plugged in on B with game controllers off: "
                             f"{res.facts['pad']}")
        finally:
            self.settings_switch(b, "typed_gamepad", True, res)


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("--work", type=Path, required=True, help="where box-a.qcow2 is")
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--commit", default="unknown")
    ap.add_argument("--tilo-vm", default="tilo-vm")
    ap.add_argument("--hold", type=int, default=0, help="keep the boxes up this long after the run")
    return UseRun(ap.parse_args()).main()


if __name__ == "__main__":
    sys.exit(main())
