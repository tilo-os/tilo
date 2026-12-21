#!/usr/bin/env python3
"""A newcomer finds their way around the desktop, in a Tilo shell.

Someone new to Tilo opens their workspace, adds a strip, switches to another workspace and back,
finds their settings and picks a light and a dark look there, all through what the bar and the
workspace show: the controls the shell publishes, pressed where they stand. Then they come back to
their desk the next day: what they arranged is where they left it. No keyboard chord a newcomer would not know is used to find
anything, so what is recorded is that each thing was findable.

Every step's pass or fail is read off the shell's own state: the state dump (the workspaces it
holds and which is in front, the strip it is on) and the controls it shows by their accessible
names and whether each shows itself chosen, never off what a press answered. What the look and the
accent are set to is read from the appearance settings the person changed.

    python3 desktop-easy.py OUT_DIR
"""

from __future__ import annotations

import json
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from mail_provider import press_in, window_named  # noqa: E402
from story import (  # noqa: E402
    UNNAMED_STRIP, Failed, Person, Story, bar_strip, bar_workspace, front, front_strip_name,
    strips_in_front, until, walk, workspaces,
)

SETTINGS = "so.tilo.settings"
APPS = "files settings"
# The tilolang apps beside them, by their directory under apps/tl.
TILOLANG = ("tasks",)
# Settings' page with the look, as Settings names it, and its light-or-dark choice.
APPEARANCE_PAGE = "Appearance"
MODE = "Mode"


def drawn(one: Person, app_id: str) -> dict | None:
    """The window of `app_id` the shell places and has drawn: a tab with no window in it, or one
    that never drew, shows the person nothing, whatever its accessible names say."""
    window = window_named(one, app_id)
    return window if window and window.get("frames") else None


def picks_mode(one: Person, mode: str) -> None:
    """Pick the `mode` look on the Appearance page of the Settings window that is open, as a person
    goes on from the settings they just found, and read back that the mode shows itself chosen and
    the appearance setting holds it."""
    settings = until("Settings, where the look is picked, drawn",
                     lambda: drawn(one, SETTINGS), 30, 0.25)
    if not one.target(MODE, exact=False):
        # The bar and pane title repeat the page's name. Only the sidebar
        # entry opens the page, and it can start left of the window inset.
        item = until("the Appearance sidebar button", lambda: next(
            (t for t in one.targets() if t["name"] == APPEARANCE_PAGE and t["pressable"]),
            None), 15, 0.2)
        x, y, width, height = item["rect"]
        one.session.click_at(x + width / 2, y + height / 2)
    until(f"the {MODE} setting", lambda: one.target(MODE, exact=False), 30, 0.2)
    press_in(one, mode, settings, f"the {mode} look")
    chosen(one, mode, f"the {mode} look")
    holds(one, "mode", mode.lower())
    # The look changes through the shell's motion: the shot is of where it came to rest.
    time.sleep(1.0)


def picks_accent(one: Person, accent: str) -> None:
    """Pick the named swatch in Settings and check the appearance the session publishes."""
    settings = until("Settings, where the accent is picked, drawn",
                     lambda: drawn(one, SETTINGS), 30, 0.25)
    press_in(one, accent, settings, f"the {accent} swatch")
    holds(one, "accent", accent.lower())
    time.sleep(1.0)


def holds(one: Person, key: str, value: str) -> None:
    """Check both the saved preference and the look the compositor is drawing."""
    last = {}

    def applied():
        found = one.session.control({"op": "settings"})
        appearance = (found.get("answer") or {}).get("appearance") or {}
        last.update(saved=appearance.get(key), dark=found.get("draws_dark"))
        return last["saved"] == value and (key != "mode" or last["dark"] is (value == "dark"))

    try:
        until(f"the appearance to hold the {value} {key}", applied, 15, 0.2)
    except Failed as error:
        raise Failed(f"{error}, last observed {last}") from error


def chosen(one: Person, name: str, what: str) -> dict:
    """The preview card itself carries the selection. Its caption repeats its name."""
    def held():
        return next((t for t in one.targets()
                     if t["name"] == name and t["pressable"] and t["selected"]), None)
    return until(f"{what} to show itself chosen", held, 15, 0.2)


def no_sheets(one: Person) -> None:
    """No sheet stands over Settings: opening it must ask nothing before the person touches a
    control, and a question about a pane they never opened would take their clicks instead."""
    workspace = front(one)
    if not workspace:
        raise Failed("Settings opened without a workspace in front")
    reading = one.session.record(workspace["id"], "tilo.invocations", "")
    listing, = reading["records"]
    pending = [call for call in listing["value"]["items"]
               if call["status"] == "waiting" and call.get("asked")]
    if pending:
        raise Failed(f"a sheet stands over Settings before a look is picked: "
                     f"{json.dumps(pending)[:800]}")


def steps(story: Story) -> None:
    robin = story.person("Robin")
    robin.prepare(APPS, TILOLANG)
    first: dict = {}

    def opens():
        took = robin.start(apps=APPS, tilolang=TILOLANG)
        story.timing("Robin's session start, to its first frame", took["tookMs"])
        story.timing("Robin's session start, to its first frame, with the development launcher's installing", took["launcherMs"])
        first["workspace"] = until("their workspace, named in the bar",
                                   lambda: bar_workspace(robin), 60)
        until("their shell holding a workspace", lambda: front(robin), 30)
        return {"tookMs": took["tookMs"]}

    story.step("A newcomer opens their workspace", opens, people=[robin])

    def adds_strip():
        # The bar's strip control opens the workspace's strips, where New strip makes one at the
        # end, a press goes to it, and the strip in front's Rename asks for its name in place.
        was = until("the strip in front, named in the bar", lambda: front_strip_name(robin), 30)
        before = len(strips_in_front(robin))
        robin.press(bar_strip(robin) or was, "the strip in the bar")
        robin.press("New strip", "the strip menu's New strip")

        def held():
            strips = strips_in_front(robin)
            return strips if len(strips) == before + 1 else None

        strips = until("another strip in the workspace", held, 20, 0.2)
        made = (strips[-1].get("name") or "").strip() or UNNAMED_STRIP.format(number=len(strips))
        # Reopen the switcher and check that the new strip can be selected by name.
        robin.press(bar_strip(robin) or was, "the strip in the bar")
        robin.press(made, f"{made} in the strip switcher")
        until("the new strip in front", lambda: front_strip_name(robin) == made, 20, 0.2)
        robin.press(made, f"the strip in the bar ({made})")
        robin.press(f"Rename {made}", f"Rename {made} in the strip menu")
        field = until("the new strip's name, asked in place", lambda: robin.target("Strip name"),
                      20, 0.2)
        robin.press("Strip name", "the new strip's name field")
        robin.session.type("Writing")
        robin.session.key("Enter")
        try:
            until("the bar naming the strip Writing",
                  lambda: bar_strip(robin) == "Writing", 15, 0.2)
        finally:
            story.note("strip-controls", robin.targets())
            story.note("strip-field", field)

    story.step("They add a strip", adds_strip, people=[robin])

    def switches_and_back():
        # The bar's workspace name opens the workspaces: the one they are in, a new one, and a
        # way to make one.
        made = bar_workspace(robin)
        robin.press(made, "the workspace in the bar")
        if made != first["workspace"]:
            raise Failed(f"the bar names {made!r}, not the workspace they arrived in "
                         f"({first['workspace']!r})")
        robin.press("New workspace", "the switcher's New workspace")

        def another():
            """The bar naming a workspace that is not the one they arrived in."""
            name = bar_workspace(robin)
            return name if name and name != first["workspace"] else None

        second = until("another workspace in the bar", another, 30, 0.25)
        until("the new workspace holding", lambda: len(workspaces(robin)) == 2, 20, 0.25)
        # And back: the bar's name opens the switcher, where the workspace they arrived in is
        # listed by its name.
        robin.press(second, f"the workspace in the bar ({second})")
        robin.press(first["workspace"], f"{first['workspace']} in the switcher")
        until("the workspace they arrived in, in front again",
              lambda: bar_workspace(robin) == first["workspace"], 15, 0.25)
        story.note("workspaces", [w.get("id") for w in workspaces(robin)])

    story.step("They switch to another workspace and back", switches_and_back, people=[robin])

    def finds_settings():
        # The Tilo menu on the bar holds Settings, where a newcomer who does not know a chord
        # looks for it.
        robin.press("Tilo", "the Tilo menu on the bar")
        took = time.monotonic()
        robin.press("Settings", "Settings in the Tilo menu")
        until("Settings' window, placed and drawn", lambda: drawn(robin, SETTINGS), 60, 0.25)
        # Its own pages, so what opened is Settings and not a window named after it.
        until("Settings' own pages", lambda: robin.shows(APPEARANCE_PAGE), 30, 0.25)
        story.timing("Settings, from the press to its window", (time.monotonic() - took) * 1000)

    story.step("They find their settings", finds_settings, people=[robin])

    def picks_looks():
        # Opening Settings asks nothing: a sheet about a pane they never opened would take the
        # first click instead of the control they meant.
        no_sheets(robin)
        # The accent is the settings' own word for a colour, and it follows the look: picked
        # dark, the same accent comes along into the light one.
        # A fresh desktop can draw dark without a stored preference. Make
        # the first tested change cross schemes even on those machines.
        if robin.session.control({"op": "settings"}).get("draws_dark"):
            picks_mode(robin, "Light")
        picks_mode(robin, "Dark")
        picks_accent(robin, "Pink")
        story.shot(robin, "the dark look with the pink accent")
        picks_mode(robin, "Light")
        holds(robin, "accent", "pink")
        story.shot(robin, "the light look with the pink accent")

    story.step("They pick a light and a dark look", picks_looks, people=[robin])

    def comes_back():
        # Their computer starts again with what it kept: the workspaces, the strip they made, and
        # the one they were in, as they left them.
        made = [w.get("id") for w in workspaces(robin)]
        robin.stop()
        took = robin.start(apps=APPS, tilolang=TILOLANG, fresh=False)
        until("the workspace they were in, named in the bar",
              lambda: bar_workspace(robin) == first["workspace"], 60, 0.25)
        until("both their workspaces",
              lambda: sorted(w.get("id") for w in workspaces(robin)) == sorted(made), 30, 0.25)
        # The bar names the strip they were on, without anything being opened over the desk, and
        # the Settings window they left there opens again and draws.
        until("the Writing strip they made, named in the bar",
              lambda: bar_strip(robin) == "Writing", 15, 0.2)
        until("Settings' window again, placed and drawn", lambda: drawn(robin, SETTINGS), 60, 0.25)
        holds(robin, "mode", "light")
        holds(robin, "accent", "pink")
        return {"tookMs": took["tookMs"]}

    story.step("They come back to their desk", comes_back, people=[robin])


if __name__ == "__main__":
    if len(sys.argv) != 2:
        print("usage: desktop-easy.py OUT_DIR", file=sys.stderr)
        sys.exit(2)
    sys.exit(walk("desktop-easy", Path(sys.argv[1]), steps))
