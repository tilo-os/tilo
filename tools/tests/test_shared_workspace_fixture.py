"""Offline checks for the two-person session proofs. No desktop or account starts."""

from pathlib import Path
import sys
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "scripts/headless-examples"))
import two_people as proof
from real_apps import receipt


def reading(active, *ids, locked=False, held=True):
    return {"chrome": {"session_locked": locked},
            "workspace_tree": {"active": active, "workspaces": [{"id": i} for i in ids]},
            "held_workspaces": [{"workspace": active}] if held else []}


class SharedWorkspace(unittest.TestCase):
    def setUp(self):
        self.host = Mock()
        self.host.actions.return_value = [{"action": {"address": {
            "resource": "session:invite", "action": "issue-invitation"}}}]
        self.host.invoke.return_value = receipt({"message": {"Receipt": {
            "status": {"Completed": {"output": None}}}}})

    def test_wait_for_new_active_and_held(self):
        home = reading("home", "home")
        self.host.state_dump.side_effect = [
            home, home, reading("shared", "home", "shared", held=False),
            reading("shared", "home", "shared", locked=True),
            reading("shared", "home", "shared")]
        with patch("real_apps.time.sleep"):
            self.assertEqual(proof.make_shared_workspace(self.host), "shared")
        self.host.invoke.assert_called_once_with("so.tilo.session", "desktop:chrome",
                                                 "new-workspace", {})
        self.assertEqual(self.host.state_dump.call_count, 5)

    def test_ambiguous_creation(self):
        self.host.state_dump.side_effect = [
            reading("home", "home"), reading("other", "home", "shared", "other")]
        with self.assertRaises(proof.Failed):
            proof.make_shared_workspace(self.host)

    def test_incomplete_creation(self):
        self.host.state_dump.return_value = reading("home", "home")
        for status in ("Accepted", {"Failed": {}}):
            self.host.invoke.return_value = status
            with self.assertRaises(proof.Failed):
                proof.make_shared_workspace(self.host)

    def test_left_before_invitation(self):
        self.host.state_dump.return_value = reading("home", "home", "shared")
        with self.assertRaises(proof.Failed):
            proof.invitation(self.host, "shared")
        self.host.invoke_row.assert_not_called()

    def test_invitation_names_the_workspace_even_if_focus_moves_at_dispatch(self):
        self.host.state_dump.return_value = reading("shared", "home", "shared")

        def dispatch(row, args):
            self.host.state_dump.return_value = reading("home", "home", "shared")
            self.assertEqual(args, {"workspace": "shared", "role": "editor",
                                    "expires_in_seconds": 3600})
            return {"Completed": {"output": {"value": {"link": "fictional"}}}}

        self.host.invoke_row.side_effect = dispatch
        self.assertEqual(proof.invitation(self.host, "shared"), "fictional")
