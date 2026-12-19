"""The two-member Mail proof must observe a reply without making one to diagnose it."""

import importlib.util
from pathlib import Path
import sys
import unittest
from unittest.mock import Mock, patch

examples = Path(__file__).resolve().parents[2] / "scripts/headless-examples"
sys.path.insert(0, str(examples))
from test_app_walk import WORKSPACE, OTHER_WORKSPACE, wire_state, wire_window, client_control

spec = importlib.util.spec_from_file_location("mail_proof", examples / "mail-two-members-proof.py")
proof = importlib.util.module_from_spec(spec)
spec.loader.exec_module(proof)
ROOT = "tl:so.tilo.mail:root-test"
DRAFT = ROOT + "/draft"
THREAD = ROOT + "/thread"


def control(name):
    rect = [150, 100, 60, 32]
    button = name in ("Reply", "Send")
    return dict(name=name, role="Button" if button else "Label", pressable=button,
                actions=["activate"] if button else [], rect=rect, shown=rect,
                identity=THREAD + "\x1freply" if name == "Reply" else None)


class MailReply(unittest.TestCase):
    def setUp(self):
        self.session = Mock(tag="host")
        self.session.log.return_value = ""
        self.window = wire_window(proof.MAIL, title=proof.SUBJECT)
        self.session.windows.return_value = [self.window]
        self.session.state_dump.return_value = wire_state(self.window)
        self.session.targets.return_value = [control("Reply")]
        self.session.control.side_effect = self.request
        self.session.guarded.side_effect = self.press
        self.controls = ["To", "Subject", "Attach", "Discard", "Add an account to send"]
        self.fields = dict(to="grace@navy.example", subject="Re: Quarterly invoices",
                           body="\n\nOn 2026-11-12T09:30:00Z, Grace Hopper wrote:\n> Please confirm the totals by Friday.\n",
                           cc="", bcc="", sent=False, in_reply_to=proof.MESSAGE_ID,
                           conversation=proof.MESSAGE_ID, **{"from": ""})
        self.ids = []
        self.after = [DRAFT]
        self.account = False
        self.reader = "2"
        self.refusal = False
        self.change = lambda: None
        self.reads = 0
        self.replies = []

    def press(self, *args):
        self.window.update(title="Re: Quarterly invoices", resource=DRAFT)
        self.session.targets.return_value = list(map(control, self.controls))
        self.ids = self.after
        self.change()
        return {"ok": {}}

    def listing(self, session, app, workspace):
        self.assertEqual((session, app, workspace), (self.session, proof.MAIL, WORKSPACE))
        return self.reader, [dict(app_id=app, provider=self.reader, resource=dict(id=item),
                                  action=dict(address=dict(resource=item, action="read")))
                             for item in (ROOT, *self.ids)]

    def request(self, request):
        if "op" in request:
            return client_control(self.session, request)
        ask = request["message"]["Invoke"]
        item = ask["target"]["address"]["resource"]
        self.assertEqual(ask["target"], dict(provider="2", address=dict(resource=item, action="read")))
        self.assertEqual(ask["argument"], {"Json": {}})
        if item == ROOT:
            fields = dict(drafts=dict(count=len(self.ids), items=[dict(item=i) for i in self.ids]),
                          accounts=dict(count=int(self.account), items=[{}] if self.account else []))
            value = dict(item=item, fields=fields)
        else:
            self.assertEqual(item, DRAFT)
            self.reads += 1
            value = dict(item=item, kind="tl.so.tilo.mail.Draft", created=dict(who=dict(actor="Ada")),
                         fields=self.fields.copy())
        status = {"Rejected": {"error": "NotPermitted"}} if self.refusal else {"Completed": {"output": {"value": value}}}
        return dict(version=request["version"], message=dict(Receipt=dict(
            invocation=ask["invocation"], status=status)))

    def observe(self, between=lambda: None):
        def twice(what, check, *args):
            self.assertIsNone(check())
            between()
            return check() or self.fail_timeout(what)

        made = [dict(id="root-test/" + key, address=ROOT + "/" + key) for key in ("thread", "message")]
        value = dict(id=made[1]["id"], made=made, kind="tl.so.tilo.mail.Message", app=proof.MAIL)
        with patch.object(proof, "live_listing", self.listing), patch.object(proof, "shown"), \
                patch.object(proof, "until", twice):
            return proof.reply(self.session, None, WORKSPACE, dict(Completed=dict(output=dict(value=value))),
                               self.replies)

    @staticmethod
    def fail_timeout(what):
        raise proof.Failed(what)

    def test_recovered_reply(self):
        self.assertIn("Add an account to send", self.observe()["composer"])
        self.assertEqual(self.reads, 2)
        self.session.guarded.assert_called_once()

    def test_account_requires_send(self):
        self.account = True
        self.fields["from"] = "office"
        with self.assertRaises(proof.Failed):
            self.observe()
        self.setUp()
        self.account = True
        self.fields["from"] = "office"
        self.controls[-1] = "Send"
        self.assertIn("Send", self.observe()["composer"])

    def test_no_diagnostic_action_on_timeout(self):
        for name in self.controls.copy():
            self.setUp()
            self.controls.remove(name)
            with self.assertRaises(proof.Failed):
                self.observe()
            self.session.guarded.assert_called_once()
            self.session.invoke_row.assert_not_called()
            self.session.click_doing.assert_not_called()

    def test_wrong_content(self):
        for field in ("to", "subject", "body", "in_reply_to", "conversation", "bcc"):
            self.setUp()
            self.fields[field] = "other"
            with self.assertRaises(proof.Failed):
                self.observe()

    def test_changed_scope(self):
        for change in (lambda: self.window.update(window=3),
                       lambda: self.window.update(resource=THREAD),
                       lambda: setattr(self, "reader", "3"),
                       lambda: setattr(self.session.state_dump, "return_value",
                                       wire_state(self.window, workspace=OTHER_WORKSPACE))):
            self.setUp()
            self.change = change
            with self.assertRaises(proof.Failed):
                self.observe()

    def test_stale_ambiguous_or_unstable(self):
        self.ids = [DRAFT]
        with self.assertRaises(proof.Failed):
            self.observe()
        self.setUp()
        self.after.append(ROOT + "/another")
        with self.assertRaises(proof.Failed):
            self.observe()
        self.setUp()
        with self.assertRaises(proof.Failed):
            self.observe(lambda: self.ids.clear())

    def test_same_author_or_reused_draft(self):
        for prior in [(DRAFT, "Bo"), (ROOT + "/prior", "Ada")]:
            self.setUp()
            self.replies.append(prior)
            with self.assertRaisesRegex(proof.Failed, "separate authors"):
                self.observe()

    def test_wrong_thread_and_visible_failure(self):
        self.session.targets.return_value[0]["identity"] = ROOT + "/other\x1freply"
        with self.assertRaises(proof.Failed):
            self.observe()
        self.session.guarded.assert_not_called()
        self.setUp()
        self.controls.append("Save failed")
        with self.assertRaisesRegex(proof.Failed, "save failure"):
            self.observe()

    def test_refusals(self):
        refusal = "so.tilo.mail a change was refused: may not write the unit (document)"
        self.session.log.return_value = refusal
        with self.assertRaisesRegex(proof.Failed, "document write refused"):
            self.observe()
        self.session.guarded.assert_not_called()
        self.setUp()
        self.change = lambda: setattr(self.session.log, "return_value", refusal)
        with self.assertRaisesRegex(proof.Failed, "document write refused"):
            self.observe()
        self.setUp()
        self.change = lambda: setattr(self, "refusal", True)
        with self.assertRaises(proof.Failed):
            self.observe()
        self.session.guarded.assert_called_once()
