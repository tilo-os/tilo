"""Replay fictional actions through a disposable daemon and a loopback model."""

from copy import deepcopy
from http.server import ThreadingHTTPServer
import json
from pathlib import Path
import sys
import threading
from types import SimpleNamespace
import unittest


TESTS = Path(__file__).resolve().parent
sys.path[:0] = [str(TESTS), str(TESTS.parent / "tilo-local/examples")]
try:
    import bench_tasks as replay
    import test_assistant_bench as scenarios
    from test_tilo_local_assignments import LocalModel, handoff
finally:
    del sys.path[:2]


class RecordedActions(unittest.TestCase):
    def test_invalid_recordings_cannot_reuse_results_from_an_earlier_run(self):
        _, recording = scenarios.order_scenario()
        recording["days"][0]["attempts"][0]["arguments"]["seconds"] = -1
        with self.assertRaises(ValueError):
            replay.run_work(recording, None)
        self.assertTrue(all(day["work"] == [] for day in recording["days"]))

    def test_a_retired_reply_does_not_override_the_direct_task_read(self):
        _, recording = scenarios.order_scenario()
        _, updated, last = recording["days"]
        before = updated["work"][0]
        saved = last["work"][0]
        args = last["attempts"][0]["arguments"]
        h = SimpleNamespace(TASKS="tasks", action=lambda *a, **k: "[]")
        for edit in [
            {"state": "in_review"},
            {"task": "another-task"},
            {"generation": "another-generation"},
            {"question": "Still pending?"},
            {"finding": "A new finding"},
        ]:
            with self.subTest(edit=edit), self.assertRaises(RuntimeError):
                replay._verify_retirement(h, before, dict(saved, **edit), args)
        # The specific read says cancelled but the result is still in the review list.
        h.action = lambda *a, **k: json.dumps([{"task": saved["task"]}])
        with self.assertRaises(RuntimeError):
            replay._verify_retirement(h, before, saved, args)

    def test_retirement_only_targets_the_original_simulated_submission(self):
        _, recording = scenarios.order_scenario()
        actions = list(replay._actions(recording))
        self.assertEqual(
            [a for _, a, _, _ in actions],
            ["submit_assignment", "refresh_assignment", "retire_assignment"],
        )
        self.assertEqual({key for _, _, _, key in actions}, {scenarios.SUBMISSION})
        self.assertTrue(all(not d["work"] for d in recording["days"]))
        for field, value in [
            ("resource", "tl:so.tilo.tasks:root-tasks/unknown"),
            ("resource", "tl:so.tilo.tasks:root-external/" + scenarios.SUBMISSION),
            ("simulatedDestination", False),
            ("arguments", None),
        ]:
            with self.subTest(field=field), self.assertRaises(ValueError):
                report = deepcopy(recording)
                report["days"][2]["attempts"][0][field] = value
                list(replay._actions(report))
        for field, value in [
            ("submission", "other"),
            ("anchor", "other"),
            ("revision", " "),
            ("who", "unexpected"),
            ("snapshot", "not accepted here"),
        ]:
            with self.subTest(field=field), self.assertRaises(ValueError):
                report = deepcopy(recording)
                report["days"][2]["attempts"][0]["arguments"][field] = value
                list(replay._actions(report))


@unittest.skipUnless(
    all(
        (handoff.BIN / name).is_file()
        for name in ("tilo", "tilo-local", "tilo-runtime")
    ),
    "Build the local development binaries to exercise the actual Tasks service.",
)
class TaskRetirement(unittest.TestCase):
    def setUp(self):
        server = self.enterContext(ThreadingHTTPServer(("127.0.0.1", 0), LocalModel))
        self.gateway = SimpleNamespace(
            model="fixture",
            endpoint=f"http://127.0.0.1:{server.server_port}/v1",
            port=server.server_port,
        )
        self.answers = []
        self.requests = []

        def answer(request):
            self.requests.append(request)
            content = (
                self.answers.pop(0) if self.answers else {"draft": "Unexpected work"}
            )
            return {"content": json.dumps(content)}

        server.reply = answer
        thread = threading.Thread(
            target=server.serve_forever, args=(0.05,), daemon=True
        )
        thread.start()
        self.addCleanup(thread.join)
        self.addCleanup(server.shutdown)

    def test_the_clock_can_trigger_one_promised_update_without_another_upload(self):
        bench = scenarios.bench
        try:
            binary = bench.test_binary()
        except SystemExit as exc:
            self.skipTest(str(exc))
        case = json.loads((bench.CASES / "overdue.json").read_text())
        promise = "I will update you by 12:00 today even if I have not heard back."
        # A dependency remains outstanding in both reviews. The person's
        # own promised update comes due between the two. No further sync.
        review = {
            "callsToAction": [
                {
                    "area": "Collections",
                    "title": "Update Bev on collection",
                    "source": "Mail",
                    "status": "waiting-on-other",
                    "evidence": "The workshop has not confirmed the repair. " + promise,
                    "promised": promise,
                    "reviewAt": "2026-11-19T12:00:00Z",
                    "sourceRefs": ["src:mail-001", "src:mail-002", "src:msg-001"],
                }
            ],
            "resolvedLoopIds": [],
        }
        self.answers = [
            review,
            review,
            {"draft": "Hi Bev, I’m still waiting for confirmation about the stool."},
        ]
        report = bench.analyze(case, self.gateway, binary)
        self.assertEqual(len(self.requests), 2)
        self.assertEqual([len(day["attempts"]) for day in report["days"]], [0, 1, 0])
        self.assertEqual(report["days"][-1]["status"], "unchanged")
        replay.run_work(report, self.gateway)
        ratings = bench.grade(case, report)
        self.assertTrue(all(check["pass"] for check in ratings), ratings)
        self.assertEqual(len(self.requests), 3)
        self.assertTrue(all(not request.get("tools") for request in self.requests))
        self.assertTrue(
            all(
                request.get("response_format") == {"type": "json_object"}
                for request in self.requests
            )
        )

    def run_verified(self, scenario):
        case, report = scenario()
        for day in report["days"]:
            day.pop("work")
        expected = len(self.answers)
        replay.run_work(report, self.gateway)
        self.assertEqual(
            len(self.requests), expected, "retirement must not rerun the assistant"
        )
        self.assertTrue(all(not r.get("tools") for r in self.requests))
        return report, scenarios.bench.grade(case, report)

    def test_updated_draft_is_cancelled_on_the_same_task_after_restart(self):
        self.answers = [
            {"draft": "Sol, please prepare 20 sketch packs."},
            {"draft": "Sol, please amend the quantity to 17 sketch packs."},
        ]
        report, grades = self.run_verified(scenarios.order_scenario)
        self.assertTrue(all(g["pass"] for g in grades), grades)
        first, second, last = [day["work"][0] for day in report["days"]]
        self.assertEqual(first["task"], second["task"])
        self.assertNotEqual(first["run"], second["run"])
        self.assertEqual(last["state"], "cancelled")
        self.assertEqual(last["disposition"], "retired")
        self.assertTrue(last["observedAfterRestart"])
        for field in ("task", "run", "anchor", "revision", "generation", "finding"):
            self.assertEqual(last[field], second[field], field)

    def test_an_obsolete_question_is_withdrawn_without_answering_it(self):
        self.answers = [
            {
                "question": "Ivo, pay €40 or move to Friday at no cost? Please decide by 16:00."
            }
        ]
        report, grades = self.run_verified(scenarios.question_scenario)
        self.assertTrue(all(g["pass"] for g in grades), grades)
        _, ask, close = report["days"]
        self.assertEqual(ask["work"][0]["state"], "needs_answer")
        [cancelled] = close["work"]
        self.assertEqual(cancelled["state"], "cancelled")
        self.assertEqual(cancelled["task"], ask["work"][0]["task"])
        self.assertIsNone(cancelled["question"])
        self.assertIsNone(cancelled["finding"])

    def test_an_update_that_could_not_run_cannot_authorize_retirement(self):
        # The recorder acknowledged revision two. Tasks still has the question
        # from revision one, so a retirement citing revision two must be refused.
        self.answers = [{"question": "Which quantity should I use?"}]
        report, grades = self.run_verified(scenarios.order_scenario)
        first, update, final = [day["work"][0] for day in report["days"]]
        self.assertEqual(update["disposition"], "waiting")
        self.assertEqual(final["disposition"], "rejected")
        self.assertEqual(final["state"], "needs_answer")
        self.assertEqual(final["question"], first["question"])
        self.assertFalse(final["observedAfterRestart"])
        self.assertFalse(grades[2]["pass"])
        self.assertFalse(grades[2]["saved"])

    def test_reverting_a_persons_edit_does_not_remove_its_protection(self):
        self.answers = [{"draft": "Proposed quantity"}]
        _, report = scenarios.order_scenario()
        (_, _, args, key), _, (_, _, retire, _) = replay._actions(report)
        with replay._daemon(self.gateway) as (h, server, chat, worker):
            made = replay._dispatch(
                h, server, chat, h.TASKS + "#submit_assignment", dict(args, who=worker)
            )
            task = made["id"]
            tasks = {key: task}
            before = replay._read(h, tasks, task, 45)
            self.assertEqual(before["state"], "in_review")
            for title in ("A personal edit", args["goal"]):
                h.action(h.task_path(task) + "#retitle", title=title)
            decision = replay._dispatch(
                h,
                server,
                chat,
                h.task_path(task) + "#retire_assignment",
                dict(retire, revision=args["revision"]),
            )
            self.assertEqual(decision, "kept")
            h.stop()
            h.check_destination(h.start())
            self.assertEqual(replay._read(h, tasks, task, 0), before)
            self.assertEqual(len(self.requests), 1)


if __name__ == "__main__":
    unittest.main()
