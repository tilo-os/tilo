"""Run the installed desktop's tab check against a scripted AT-SPI window list."""
import contextlib
import io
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
        function = script[script.index("new_tab_check() {"):script.index("new_tab_check Files")]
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
