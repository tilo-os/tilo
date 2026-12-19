"""Both fresh Chat windows must be ready before the first physical press."""

import importlib.util
from pathlib import Path
import sys
import unittest
from unittest.mock import Mock, patch

examples = Path(__file__).resolve().parents[2] / "scripts/headless-examples"
sys.path.insert(0, str(examples))
from test_app_walk import WORKSPACE, OTHER_WORKSPACE, wire_state, wire_window, client_control

spec = importlib.util.spec_from_file_location("hosted_names", examples / "hosted-names-proof.py")
proof = importlib.util.module_from_spec(spec)
spec.loader.exec_module(proof)


def desktop():
    session = Mock()
    window = wire_window(proof.CHAT, title="Channels")
    session.windows.return_value = [window]
    session.state_dump.return_value = wire_state(window)
    session.guarded.return_value = {"ok": {}}
    session.control.side_effect = lambda request: client_control(session, request)
    targets = []
    for name, x in [("Everyone", 20), ("No channels yet", 500), ("New channel", 200)]:
        rect = [x, 80, 40, 30]
        button = name == "New channel"
        targets.append(dict(name=name, role="Button" if button else "Label",
                            pressable=button, rect=rect, shown=rect,
                            actions=["activate"] if button else [],
                            identity="tl:so.tilo.chat:root-example\x1fnew_channel" if button else None))
    session.targets.return_value = targets
    return session


class ChatOpening(unittest.TestCase):
    def test_two_empty_clients_one_host_press(self):
        ada, bo = desktop(), desktop()
        proof.start_channel(ada, bo, WORKSPACE)
        ada.guarded.assert_called_once_with(220, 95, "left")
        bo.guarded.assert_not_called()

    def test_each_control_must_be_visible_in_each_client(self):
        for side in (0, 1):
            for index in range(3):
                pair = desktop(), desktop()
                pair[side].targets.return_value[index]["shown"] = None
                with patch.object(proof, "until", side_effect=self.once), self.assertRaises(proof.Failed):
                    proof.start_channel(*pair, WORKSPACE)
                for session in pair:
                    session.guarded.assert_not_called()

    @staticmethod
    def once(what, read):
        result = read()
        if not result:
            raise proof.Failed(what)
        return result

    def test_wrong_workspace_and_cover(self):
        session = desktop()
        window, = session.windows.return_value
        session.state_dump.return_value = wire_state(window, workspace=OTHER_WORKSPACE)
        with self.assertRaises(proof.Failed):
            proof.opening(session, WORKSPACE)
        session.state_dump.return_value = wire_state(window)
        session.targets.return_value.append(dict(session.targets.return_value[-1], name=""))
        with self.assertRaises(proof.Failed):
            proof.opening(session, WORKSPACE)
        window["surface"]["covered_by"] = [2]
        self.assertIsNone(proof.opening(session, WORKSPACE))

    def test_stale_client_on_either_side(self):
        for side in (0, 1):
            pair = desktop(), desktop()
            targets = pair[side].targets.return_value
            pair[side].control.side_effect = [{"stamp": c * 64, "targets": targets} for c in "ab"]
            with self.assertRaisesRegex(proof.Failed, "changed"):
                proof.start_channel(*pair, WORKSPACE)
            pair[0].guarded.assert_not_called()

    def test_wrong_disabled_and_ambiguous_button(self):
        session = desktop()
        controls = session.targets.return_value
        button = controls[-1]
        for changes in ({"identity": "tl:so.tilo.chat:root-example\x1fnew_category"},
                        {"pressable": False, "actions": []}):
            session.targets.return_value = controls[:-1] + [dict(button, **changes)]
            self.assertIsNone(proof.opening(session, WORKSPACE))
        session.targets.return_value = controls + [button.copy()]
        self.assertIsNone(proof.opening(session, WORKSPACE))
