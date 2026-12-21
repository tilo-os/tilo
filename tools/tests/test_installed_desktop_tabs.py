"""Run the installed desktop's tab check against a scripted AT-SPI window list."""
import contextlib
import io
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]
with patch.object(sys, "path", [str(ROOT / "tools"), *sys.path]):
    import atspi_external_client as client


class InstalledDesktopTabs(unittest.TestCase):
    def test_search_opening_during_launcher_lookup_is_left_open(self):
        shell = client.AtspiClient("fixture", "session")
        launcher = {"/dock": ("Launcher", ["org.a11y.atspi.Action"])}
        visible = {**launcher, "/query": (client.APP_QUERY, ["org.a11y.atspi.EditableText"])}
        with (
            patch.object(client, "window_nodes", side_effect=[launcher, visible]),
            patch.object(client, "wait_for_shell_node", return_value="/dock"),
            patch.object(shell, "call") as press,
        ):
            self.assertEqual(client.open_search_field(shell), "/query")
        press.assert_not_called()

    def test_page_must_appear_in_the_requested_window_in_one_frame(self):
        store = client.AtspiClient("fixture", "session@/store")

        def frame(*labels):
            items = [
                [["session", path], None, ["session", parent], 0, 0, [], name]
                for path, parent, name in labels
            ]
            return json.dumps({"data": [items]})

        page = ("/store", "/", "App Store")
        steam = ("/steam", "/store", "Steam")
        warning = ("/warning", "/store", "Only built for x86_64")
        frames = [
            frame(page, steam, ("/other", "/", warning[2])),
            frame(page, warning),
            frame(page, steam, warning),
        ]
        with patch.object(client, "command", side_effect=frames) as bus:
            client.check_launch(store, 0, "App Store", ("Steam", "Only built for x86_64"))
        self.assertEqual(bus.call_count, 3)

    def test_history_needs_actions_and_a_count_in_one_snapshot(self):
        shell = client.AtspiClient("fixture", "session")
        count = {"/count": ("1,200 changes", [])}
        action = {"/change": ("Actions for this change", [])}
        with patch.object(client, "window_nodes", side_effect=[count, action, count | action]):
            self.assertIsNone(client.history_count(shell))
            self.assertIsNone(client.history_count(shell))
            self.assertEqual(client.history_count(shell), 1200)

    def test_browser_replaces_its_field_before_the_first_frame_takes_focus(self):
        browser = client.AtspiClient("fixture", "session@/duplicate")
        frames = [
            {"/label": (client.ADDRESS_FIELD, [])},
            *[{path: (client.ADDRESS_FIELD, ["org.a11y.atspi.EditableText"])}
              for path in ("/initial", "/mapped")],
        ]
        with (
            patch.object(client, "window_nodes", side_effect=frames),
            patch.object(browser, "call") as focus,
            patch.object(browser, "focused", side_effect=lambda path: path == "/mapped"),
            patch.object(client.time, "sleep"),
        ):
            client.wait_for_keyboard_focus(browser, client.ADDRESS_FIELD, 1)
        focus.assert_called_with("/mapped", "org.a11y.atspi.Component.GrabFocus", check=False)

    def test_install_waits_for_the_keyboard_across_a_store_relayout(self):
        store = client.AtspiClient("fixture", "session@/store")
        before = {"/loading": "Install"}
        after = {"/ready": "Install"}
        with (
            patch.object(client, "AtspiClient", return_value=store),
            patch.object(client, "app_labels", side_effect=[before, after, after, after]),
            patch.object(store, "offers_click", return_value=True),
            patch.object(store, "has_bounds", return_value=True),
            patch.object(store, "focused", side_effect=[False, False, False, True]),
            patch.object(store, "call", return_value="(true,)") as request,
            patch.object(client.time, "sleep"),
        ):
            client.click_in_app("fixture", "session@/store", "Install", 1, focus_only=True)
        self.assertEqual(
            [call.args for call in request.call_args_list],
            [(path, "org.a11y.atspi.Component.GrabFocus") for path in ("/loading", "/ready")],
        )

    def test_editor_failure_survives_a_blocked_close(self):
        with (
            patch.object(client, "package_id_for", return_value="so.tilo.notes"),
            patch.object(client, "open_in_session", return_value=("session@notes", 0)),
            patch.object(client, "click_in_app", side_effect=client.CheckError("no focus")),
            patch.object(client, "close_window", side_effect=client.CheckError("no Close")),
            self.assertRaises(client.CheckError) as caught,
        ):
            client.prepare_typing("bus", "Notes", "New note", Path("unused"))
        self.assertIn("no focus", str(caught.exception))
        self.assertIn("no Close", str(caught.exception))

    def test_long_note_save_failure_survives_a_blocked_close(self):
        text = "a" * 2000
        with (
            tempfile.TemporaryDirectory() as directory,
            patch.object(client, "text_nodes", return_value={"paragraph": text}),
            patch.object(client, "check_save_status", side_effect=client.CheckError("Save failed")),
            patch.object(client, "close_window", side_effect=client.CheckError("still open")) as close,
        ):
            state = Path(directory) / "note"
            state.write_text("session@notes 0")
            with self.assertRaises(client.CheckError) as caught:
                client.check_typed("bus", state, text, status="Saved")
            self.assertIn("Save failed", str(caught.exception))
            self.assertIn("still open", str(caught.exception))
            close.assert_called_once()
            self.assertFalse(state.exists())

    def check_tabs(self, windows, expected, clicks):
        # Drive the actual strip assertion and both close waits. The clock advances
        # between polls, so an unchanged window list reaches the real deadline.
        output = io.StringIO()
        status = 0
        with (
            patch.object(client, "package_id_for", return_value="so.tilo.browser"),
            patch.object(client, "open_in_session", return_value=("session@first", 0)),
            patch.object(client, "wait_for_shell_node"),
            patch.object(client, "wait_for_keyboard_focus"),
            patch.object(client, "session_windows", side_effect=windows),
            patch.object(client, "tab_lists", return_value=[["Browser", "Browser"]]),
            patch.object(client, "shell_tree", return_value={"button": "Close"}),
            patch.object(client.AtspiClient, "clickable", return_value=["button"]),
            patch.object(client.AtspiClient, "call", return_value="(true,)") as click,
            patch.object(client, "time") as clock,
            contextlib.redirect_stdout(output),
        ):
            clock.monotonic.side_effect = lambda: clock.sleep.call_count * (client.START_TIMEOUT_SECONDS + 1)
            try:
                client.new_tab("fixture", "Browser")
            except client.CheckError as error:
                status = 1
                print(error, file=output)
        self.assertEqual(click.call_count, clicks)
        if clicks and expected:
            self.assertIn("after Close, expected", output.getvalue())
        # Exercise just the host's function with the client's actual output
        # and exit status. No guest, keyboard or session is involved.
        script = (ROOT / "os/dev/test-installed-desktop.sh").read_text()
        start = script.index("new_tab_check() {")
        function = script[start:script.index("\n}", start) + 2]
        with tempfile.TemporaryDirectory() as work:
            result = subprocess.run(
                ["bash", "-eu", "-c", function + """
                TILO_RUN=$1
                vm=fixture
                at() { :; }
                fixture() {
                  if [[ $1 == keys ]]; then [[ $2 == meta_l-t ]]; return; fi
                  printf '%s' "$log_text"
                  return "$status_code"
                }
                die() { echo "$*" >&2; exit 1; }
                new_tab_check Browser
                """, "fixture", work],
                env={"log_text": output.getvalue(), "status_code": str(status)},
                capture_output=True, text=True, timeout=5,
            )
        self.assertEqual(result.returncode, int(bool(expected)), result.stdout)
        self.assertEqual(result.stderr.strip(), expected)

    def test_open_and_each_close_have_distinct_failures(self):
        one = {"shell", "first"}
        two = one | {"duplicate"}
        with self.subTest("shortcut"):
            self.check_tabs([one, one, one], "Super+T in Browser did not produce two matching tabs", 0)
        with self.subTest("duplicate stays open"):
            self.check_tabs([one, two, two, two],
                            "Super+T in Browser opened two tabs but closing the duplicate failed", 1)
        with self.subTest("original stays open"):
            self.check_tabs([one, two, one, one, one],
                            "Super+T in Browser opened two tabs but closing the original failed", 2)
        with self.subTest("both tabs close"):
            self.check_tabs([one, two, one, {"shell"}], "", 2)
