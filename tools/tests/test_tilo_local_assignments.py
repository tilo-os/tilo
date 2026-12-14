"""Exercise a full local daemon, task provider, trigger runner and model gateway."""

import importlib.util
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
import tempfile
import threading
import time
import unittest
from unittest.mock import patch
import uuid

SPEC = importlib.util.spec_from_file_location(
    "tilo_assignments",
    Path(__file__).resolve().parents[1] / "tilo-local/examples/handoff.py",
)
handoff = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(handoff)


class LocalModel(BaseHTTPRequestHandler):
    """A scripted OpenAI-compatible endpoint. It never receives a real account."""

    def log_message(self, *args):
        pass

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        response = self.server.reply(request)
        reason = "tool_calls" if "tool_calls" in response else "stop"
        prefix = {
            "id": "chatcmpl-test",
            "object": "chat.completion.chunk",
            "created": int(time.time()),
            "model": "fixture",
        }

        def event(delta, finish=None, **extra):
            choice = {"index": 0, "delta": delta, "finish_reason": finish}
            return (
                "data: " + json.dumps({**prefix, "choices": [choice], **extra}) + "\n\n"
            )

        usage = {"prompt_tokens": 109, "completion_tokens": 13, "total_tokens": 122}
        data = (
            event({"role": "assistant", **response})
            + event({}, reason, usage=usage)
            + "data: [DONE]\n\n"
        ).encode()
        try:
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Content-Length", str(len(data)))
            self.end_headers()
            self.wfile.write(data)
        except (BrokenPipeError, ConnectionResetError):
            # The old worker can disconnect before we release its response.
            pass


@unittest.skipUnless(
    all(
        (handoff.BIN / command).is_file()
        for command in ("tilo", "tilo-local", "tilo-runtime")
    ),
    "Build the local Tilo development binaries before running the daemon tests.",
)
class TaskDelivery(unittest.TestCase):
    def setUp(self):
        directory = self.enterContext(
            tempfile.TemporaryDirectory(prefix="tilo-handoff-")
        )
        self.addCleanup(os.umask, os.umask(0o077))
        server = self.enterContext(ThreadingHTTPServer(("127.0.0.1", 0), LocalModel))
        server.reply = self.reply
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        self.addCleanup(thread.join)
        self.addCleanup(server.shutdown)
        self.enterContext(
            patch.multiple(
                handoff,
                ROOT=Path(directory),
                ENDPOINT=f"http://127.0.0.1:{server.server_port}/v1",
                local_model=lambda: "fixture",
            )
        )
        self.addCleanup(handoff.stop)
        self.started = threading.Event()
        self.release = threading.Event()
        self.addCleanup(self.release.set)
        self.mode = None
        self.requests = []
        handoff.start()
        [person] = json.loads(handoff.run("tilo-runtime", "--device-info"))["people"]
        self.worker = {"agent": {"id": "scout", "person": person}}
        provider = handoff.action("workspace/models#list")["defaultProvider"]
        handoff.action(
            "workspace/models#set-model-capabilities",
            provider=provider,
            model="fixture",
            tool_calling=True,
        )

    def reply(self, request):
        self.requests.append(request)
        if self.mode == "wait" and len(self.requests) == 1:
            # A second call in one tool batch must not act past the wait.
            commands = [
                {"path": self.item + "#wait", "args": {"what": "a reply"}},
                {"path": self.item + "#retitle", "args": {"title": "Late edit"}},
            ]
            call = {
                "id": "first",
                "index": 0,
                "type": "function",
                "function": {
                    "name": "tilo_do",
                    "arguments": json.dumps({"calls": commands}),
                },
            }
            return {"content": None, "tool_calls": [call]}
        if self.mode in ("recover", "limit") and len(self.requests) == 1:
            self.started.set()
            self.release.wait(45)
            return {"content": "Obsolete answer"}
        if self.mode in ("prepare", "ask_first"):
            if self.mode == "ask_first" and len(self.requests) > 1:
                self.started.set()
                return {"content": "Received."}
            if not request.get("tools"):
                self.started.set()
                self.release.wait(40)
                return {"content": '{"draft":"24 minutes"}'}
            if len(self.requests) == 1:
                assignment = {
                    "path": handoff.TASKS + "#submit_assignment",
                    "args": {
                        "who": self.worker,
                        "submission": "estimate-first-pass",
                        "goal": "Prepare the estimate",
                        "source": "meeting",
                        "anchor": "notes",
                        "snapshot": "8 calls, 3 minutes each.",
                        "revision": "r6",
                        "independent": True,
                        "seconds": 60,
                    },
                }
                if self.mode == "ask_first":
                    assignment = {
                        "path": "tilo.initiative/proposals#propose",
                        "args": {
                            "title": "Prepare the quote",
                            "why": "A quote awaits the estimate.",
                            "kind": "estimate",
                        },
                    }
                action = {
                    "id": "make",
                    "index": 0,
                    "type": "function",
                    "function": {
                        "name": "tilo_do",
                        "arguments": json.dumps({"calls": [assignment]}),
                    },
                }
                return {"content": None, "tool_calls": [action]}
            return {"content": "I started the estimate."}
        if self.mode == "independent":
            messages = json.dumps(request["messages"])
            if "Challenge the estimate" in messages:
                return {"content": "Reviewer's own conclusion"}
            if "Add a guarantee" in messages:
                return {"content": "Revised north side draft with a guarantee"}
            if "Use the north side" in messages:
                return {"content": "North side draft"}
            self.started.set()
            self.release.wait(80)
            return {"content": '{"question":"Which side do you mean?"}'}
        return {"content": "Current answer"}

    def fields(self):
        return json.loads(handoff.run("tilo", "--json", "read", self.item))["fields"][
            "fields"
        ]

    def test_suggestions_are_an_explicit_owner_choice_across_restart(self):
        path = "workspace/proposals"
        switch = path + "#set-context-suggestions"
        self.assertFalse(handoff.action(path + "#list")["contextSuggestions"])
        self.assertTrue(
            handoff.action(switch, enabled=True, draftSeconds=90)["contextSuggestions"]
        )
        with self.assertRaises(SystemExit):
            handoff.action(switch, enabled=True, draftSeconds=601)
        handoff.stop()
        handoff.start()
        choices = json.loads(handoff.run("tilo", "--json", "read", path))["fields"]
        self.assertTrue(choices["contextSuggestions"])
        self.assertEqual(choices["draftSeconds"], 90)
        self.assertEqual(choices["proposals"], [])
        self.assertFalse(handoff.action(switch, enabled=False)["contextSuggestions"])
        off = handoff.action(path + "#list")
        self.assertFalse(off["contextSuggestions"])
        self.assertEqual(off["draftSeconds"], 0)
        self.assertEqual(self.requests, [])

    def test_an_explicit_approval_after_restart_assigns_the_same_task_once(self):
        self.mode = "ask_first"
        chat = handoff.action("so.tilo.chat#message_person", who=self.worker)
        handoff.action(
            "so.tilo.chat/" + chat["id"] + "#send",
            body="Suggest a next step, but wait for my approval.",
        )
        self.assertTrue(self.started.wait(25))
        [proposal] = handoff.action("workspace/proposals#list")["proposals"]
        self.assertEqual(proposal["state"], "proposed")
        self.item = handoff.task_path(proposal["task"]["issue"].split(":", 2)[2])
        self.assertIsNone(self.fields()["assignee"])
        self.assertEqual(len(self.requests), 2)
        handoff.stop()
        handoff.start()
        for _ in range(2):
            confirmed = handoff.action(
                "workspace/proposals#accept", proposal=proposal["id"]
            )
            self.assertEqual(confirmed["task"], proposal["task"])
            self.assertEqual(confirmed["state"], "accepted")
        until = time.monotonic() + 20
        while len(self.requests) == 2 and time.monotonic() < until:
            time.sleep(0.1)
        self.assertEqual(self.fields()["assignee"]["actor"]["member"], self.worker)
        self.assertEqual(len(self.requests), 3)

    def test_assistant_starts_one_private_draft_and_leaves_it_for_review(self):
        self.mode = "prepare"
        chat = handoff.action("so.tilo.chat#message_person", who=self.worker)
        handoff.action(
            "so.tilo.chat/" + chat["id"] + "#send",
            body="Please get a head start on the estimate.",
        )
        self.assertTrue(self.started.wait(25))
        recent = handoff.TASKS + "#recent_assignments"
        [draft] = json.loads(handoff.action(recent))
        self.assertEqual(draft["state"], "working")
        self.assertEqual(draft["anchor"], "notes")
        self.release.set()
        status = handoff.result(draft["task"], 20)
        self.assertEqual(status["finding"], "24 minutes")
        self.assertEqual(status["state"], "in_review")
        handoff.stop()
        handoff.start()
        [finished] = json.loads(handoff.action(recent, results_only=True))
        self.assertEqual(finished["task"], draft["task"])
        self.assertEqual(handoff.result(draft["task"], 0), status)
        [work] = [r for r in self.requests if not r.get("tools")]
        self.assertIn("Personal background", json.dumps(work["messages"]))

    def test_time_limit_stops_a_silent_model_until_the_person_raises_it(self):
        self.mode = "limit"
        task = handoff.action(
            handoff.TASKS + "#submit_assignment",
            submission=str(uuid.uuid4()),
            who=self.worker,
            source="notes",
            revision="r2",
            snapshot="Illustrate the difference.",
            seconds=3,
        )["id"]
        self.assertTrue(self.started.wait(25))
        paused = handoff.result(task, 12)
        self.assertEqual(paused["state"], "stopped")
        self.assertTrue(paused["needs_time"])
        self.assertEqual(paused["limit_ms"], 3000)
        self.assertGreaterEqual(paused["worked_ms"], 3000)
        self.assertFalse(paused["finding"])
        path = handoff.task_path(task)
        attempt = dict(
            generation=paused["generation"], run=paused["run"], cause="Continue"
        )
        with self.assertRaises(SystemExit):
            handoff.action(path + "#recover_assignment", **attempt)
        self.release.set()
        with self.assertRaises(SystemExit):
            handoff.action(path + "#recover_assignment", **attempt, extra_seconds=-1)
        handoff.action(path + "#recover_assignment", **attempt, extra_seconds=30)
        final = handoff.result(task, 25)
        self.assertEqual(final["finding"], "Current answer")
        self.assertEqual(final["limit_ms"], paused["worked_ms"] + 30000)
        self.assertFalse(final["needs_time"])
        with self.assertRaises(SystemExit):
            handoff.action(path + "#recover_assignment", **attempt, extra_seconds=30)
        self.assertEqual(len(self.requests), 2)

    def test_sharing_during_a_private_run_discards_its_unpublished_result(self):
        self.mode = "recover"
        task = handoff.action(
            handoff.TASKS + "#submit_assignment",
            who=self.worker,
            submission=str(uuid.uuid4()),
            source="test selection",
            snapshot="A public outline.",
            revision="selection-r3",
        )["id"]
        self.item = handoff.task_path(task)
        self.assertTrue(self.started.wait(25))
        self.assertIn("Personal background", json.dumps(self.requests[0]))
        # Disposable public test key. No invitation or connection to a device.
        handoff.action(
            "workspace/members#admit",
            person="90e7c5a0650c4b6a9e298f1f537b5e72e0519cdd79fbb2a997e36fc70cfc7831",
            role="viewer",
            name="Test viewer",
        )
        self.release.set()
        result = handoff.result(task, 20)
        self.assertEqual(result["state"], "stopped")
        self.assertFalse(result["finding"])
        self.assertNotIn("Obsolete answer", json.dumps(self.fields()))
        self.assertEqual(
            json.loads(
                handoff.action(handoff.TASKS + "#recent_assignments", results_only=True)
            ),
            [],
        )

    def test_parallel_review_and_a_question_survive_the_originating_client(self):
        self.mode = "independent"
        args = dict(
            submission=str(uuid.uuid4()),
            who=self.worker,
            source="meeting",
            anchor="section-three",
            revision="r7",
            snapshot="Excluding tax, either side costs 124.",
            goal="Finish the private quote",
        )
        create = handoff.TASKS + "#submit_assignment"
        task = handoff.action(create, **args)["id"]
        self.assertTrue(self.started.wait(30))
        self.assertEqual(handoff.action(create, **args)["id"], task)
        path = handoff.task_path(task)
        reviewer = {"agent": {**self.worker["agent"], "id": "critic"}}
        review_args = dict(
            submission=str(uuid.uuid4()),
            who=reviewer,
            question="Challenge the estimate",
        )
        review = handoff.action(path + "#request_review", **review_args)["id"]
        self.assertNotEqual(task, review)
        other = handoff.result(review, 35)
        self.assertEqual(other["finding"], "Reviewer's own conclusion")
        self.assertEqual(handoff.result(task, 0)["state"], "working")
        self.release.set()
        question = handoff.result(task, 30)
        self.assertEqual(question["state"], "needs_answer")
        self.assertEqual(question["question"], "Which side do you mean?")
        handoff.stop()
        handoff.start()
        recent = handoff.TASKS + "#recent_assignments"
        rows = json.loads(handoff.action(recent, results_only=True))
        self.assertEqual([row["task"] for row in rows], [review])
        self.assertEqual(rows[0]["review_of"], task)
        self.assertEqual(
            handoff.action(path + "#request_review", **review_args)["id"], review
        )
        self.assertEqual(handoff.result(task, 0), question)
        answer = dict(generation=question["generation"], run=question["run"])
        handoff.action(
            path + "#answer_assignment", **answer, answer="Use the north side"
        )
        final = handoff.result(task, 30)
        self.assertEqual(final["finding"], "North side draft")
        self.assertNotEqual(final["run"], question["run"])
        with self.assertRaises(SystemExit):
            handoff.action(
                path + "#answer_assignment", **answer, answer="South instead"
            )
        self.assertEqual(handoff.result(task, 0), final)
        self.assertEqual(handoff.result(review, 0), other)
        self.assertEqual(len(self.requests), 3)
        follow = dict(
            generation=final["generation"],
            run=final["run"],
            instruction="Add a guarantee",
        )
        handoff.action(path + "#continue_assignment", **follow)
        updated = handoff.result(task, 30)
        self.assertEqual(
            updated["finding"], "Revised north side draft with a guarantee"
        )
        self.assertNotEqual(updated["run"], final["run"])
        with self.assertRaises(SystemExit):
            handoff.action(path + "#continue_assignment", **follow)
        self.assertEqual(handoff.result(review, 0), other)
        self.assertEqual(len(self.requests), 4)
        self.assertIn("North side draft", json.dumps(self.requests[-1]["messages"]))
        for request in self.requests:
            self.assertFalse(request.get("tools"))
            messages = json.dumps(request["messages"])
            self.assertIn(args["snapshot"], messages)
            self.assertIn(args["anchor"], messages)
            self.assertNotIn("Reviewer's own conclusion", messages)
            if review_args["question"] in messages:
                self.assertNotIn(args["goal"], messages)
                self.assertNotIn("Personal background", messages)
            else:
                self.assertIn(args["goal"], messages)
                self.assertIn("Personal background", messages)

    def test_batch_stops_at_wait_and_resumes_from_the_answer(self):
        self.mode = "wait"
        task = handoff.action("so.tilo.tasks#new_task", title="Check the constraint")[
            "id"
        ]
        self.item = handoff.task_path(task)
        handoff.action(
            self.item + "#hand_off",
            who=self.worker,
            source="fixture",
            revision="v5",
            snapshot="Review the constraint",
            independent=False,
        )
        # The wait can be visible before its worker records usage.
        until = time.monotonic() + 45
        while True:
            row = self.fields()
            attempts = row["attempts"]["items"]
            if attempts and attempts[-1]["fields"].get("finished"):
                break
            self.assertLess(time.monotonic(), until, "the first worker never settled")
            time.sleep(0.2)
        self.assertEqual(row["title"], "Check the constraint")
        self.assertEqual(row["waiting_for"], "a reply")
        self.assertIsNone(attempts[-1]["fields"]["finding"])
        self.assertEqual(len(self.requests), 1)
        self.assertTrue(self.requests[0]["tools"])
        self.assertEqual(handoff.result(task, 0)["state"], "waiting")
        handoff.stop()
        handoff.start()
        handoff.action(self.item + "#resume", cause="the decision arrived")
        status = handoff.result(task, 45)
        self.assertEqual(status["finding"], "Current answer")
        self.assertEqual(len(self.requests), 2)
        self.assertIn("the decision arrived", json.dumps(self.requests[-1]["messages"]))

    def test_recovery_can_finish_while_old_model_is_still_silent(self):
        self.mode = "recover"
        task = handoff.action(
            "so.tilo.tasks#submit_assignment",
            submission=str(uuid.uuid4()),
            who=self.worker,
            source="fixture",
            revision="r8",
            snapshot="Pinned material",
        )["id"]
        self.item = handoff.task_path(task)
        self.assertTrue(self.started.wait(30))
        old = handoff.result(task, 0)
        self.assertEqual(old["state"], "working")
        handoff.action(
            self.item + "#recover_assignment",
            generation=old["generation"],
            run=old["run"],
            cause="The previous execution was interrupted",
        )
        replacement = handoff.result(task, 25)
        self.assertEqual(replacement["finding"], "Current answer")
        self.assertNotEqual(replacement["run"], old["run"])
        self.release.set()
        self.assertEqual(len(self.requests), 2)
        for request in self.requests:
            self.assertFalse(request.get("tools"))
            self.assertIn("Pinned material", json.dumps(request["messages"]))
        attempts = self.fields()["attempts"]["items"]
        self.assertEqual(len(attempts), 2)
        self.assertIsNone(attempts[0]["fields"]["finding"])
        self.assertEqual(attempts[1]["fields"]["finding"], "Current answer")


if __name__ == "__main__":
    unittest.main()
