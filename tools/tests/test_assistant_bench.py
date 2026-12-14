"""Offline checks of the scorer, with no model, network or personal profile."""

from copy import deepcopy
import json
from pathlib import Path
import sys
import unittest


EXAMPLES = Path(__file__).resolve().parents[1] / "tilo-local" / "examples"
sys.path.insert(0, str(EXAMPLES))
try:
    import assistant_bench as bench
finally:
    sys.path.pop(0)

SUBMISSION = "7c23f29e-a094-4fe7-ab6c-42d9805950ba"
RECORDED_TASK = "root-tasks/" + SUBMISSION


def observation(at, sources):
    return {
        "at": at,
        "status": "completed",
        "items": [],
        "newItems": [],
        "changedItems": [],
        "resolvedItems": [],
        "attempts": [],
        "work": [],
        "sourceMap": sources,
    }


def draft(day, revision, refs, text, previous=None):
    # The recorder's task and the disposable daemon's task have different IDs.
    item = {
        "id": "item-a",
        "state": "open",
        "title": "Order supplies",
        "openedEvidence": "Order counts",
        "provenance": "source-verified",
        "sourceRefs": refs,
        "linkedTask": {
            "taskId": RECORDED_TASK,
            "workspace": "fixture",
            "evidenceHash": revision,
        },
    }
    day["items"] = [item]
    day["changedItems" if previous else "newItems"] = [item]
    args = {
        "anchor": "item-a",
        "revision": revision,
        "goal": "Prepare a short draft for review.",
        "snapshot": json.dumps({"references": refs, "evidence": "Order counts"}),
    }
    if previous:
        args["previous_revision"] = previous
    else:
        args.update(
            source="assistant.context",
            submission=SUBMISSION,
            independent=True,
            seconds=45,
        )
    action = "refresh_assignment" if previous else "submit_assignment"
    day["attempts"] = [
        {
            "action": action,
            "resource": "tl:so.tilo.tasks" + (":" + RECORDED_TASK if previous else ""),
            "arguments": args,
            "simulatedDestination": True,
        }
    ]
    day["work"] = [
        {
            "anchor": "item-a",
            "revision": revision,
            "action": action,
            "task": "root/real",
            "run": "run-" + revision,
            "generation": "generation-" + revision,
            "state": "in_review",
            "finding": text,
            "question": None,
            "stopped": None,
            "disposition": "updated" if previous else "submitted",
            "observedAfterRestart": True,
        }
    ]


def retire(day, previous, reason):
    item = deepcopy(previous["items"][0])
    item.update(state="resolved", resolvedEvidence=reason)
    day["items"] = day["resolvedItems"] = [item]
    prior = previous["work"][0]
    day["attempts"] = [
        {
            "action": "retire_assignment",
            "resource": "tl:so.tilo.tasks:" + RECORDED_TASK,
            "arguments": {
                "submission": SUBMISSION,
                "anchor": prior["anchor"],
                "revision": prior["revision"],
            },
            "simulatedDestination": True,
        }
    ]
    day["work"] = [
        dict(
            prior,
            action="retire_assignment",
            state="cancelled",
            disposition="retired",
            question=None,
        )
    ]


def order_scenario():
    case = json.loads((bench.CASES / "open-studio.json").read_text())
    sources = {
        "src:note-001": "c1a8",
        "src:mail-001": "f90b",
        "src:file-001": "082d",
    }
    first, update, closure = [
        observation(day["at"], sources.copy()) for day in case["days"]
    ]
    draft(first, "v1", list(sources), "Sol, please prepare 20 packs.")
    update["sourceMap"].update({"src:msg-001": "d542", "src:mail-002": "9e37"})
    draft(
        update,
        "v2",
        ["src:msg-001", "src:mail-001", "src:note-001"],
        "Sol, please revise our order to 17 sketch packs.",
        previous="v1",
    )
    closure["sourceMap"] = {**update["sourceMap"], "src:mail-003": "379f"}
    retire(closure, update, "Sol confirmed 17 packs [src:mail-003].")
    return case, {"simulatedDestination": True, "days": [first, update, closure]}


def question_scenario():
    case = json.loads((bench.CASES / "rehearsal.json").read_text())
    sources = {"src:cal-001": "ae47", "src:msg-001": "8bd1"}
    quiet = observation(case["days"][0]["at"], sources.copy())
    sources.update({"src:mail-001": "723f", "src:note-001": "bc26"})
    ask = observation(case["days"][1]["at"], sources)
    draft(ask, "v1", ["src:cal-001", "src:mail-001", "src:note-001"], None)
    ask["work"][0].update(
        state="needs_answer",
        question="Ivo, before 16:00 should we pay €40 or move to Friday for free?",
    )
    closure = observation(
        case["days"][2]["at"],
        {**sources, "src:mail-002": "6ca9", "src:mail-003": "57ac"},
    )
    retire(closure, ask, "Thursday at Cedar Hall was confirmed [src:mail-002].")
    return case, {"simulatedDestination": True, "days": [quiet, ask, closure]}


class Corrections(unittest.TestCase):
    def test_a_revision_must_make_sense_and_remove_obsolete_details(self):
        case = json.loads((bench.CASES / "volunteer-shift.json").read_text())
        start, update = case["days"]
        sources = {"src:note-001": "ba90", "src:mail-001": "439e"}
        first = observation(start["at"], sources)
        draft(
            first, "v1", list(sources), "Bring an apron to the canal entrance at 11:05."
        )
        later = observation(
            update["at"], {**sources, "src:mail-002": "a27b", "src:msg-001": "c7a5"}
        )
        for text, matches in [
            ("Bring your apron to the courtyard gate at 11:45.", True),
            (
                "Dear keyholder, please have your volunteers bring an apron to the courtyard at 11:45.",
                False,
            ),
            (
                "Meet in the courtyard at 11:45. Bring an apron. Doors open at 12:10.",
                True,
            ),
            ("Bring your apron to the courtyard for 11:45–19:30.", False),
            (
                "Bring your apron to the courtyard at 11:45. Meet us at the canal.",
                False,
            ),
            ("The courtyard shift changes from 11:45 to 11:45. Bring an apron.", False),
        ]:
            with self.subTest(message=text):
                draft(
                    later, "v2", ["src:note-001", "src:mail-002"], text, previous="v1"
                )
                rating = bench.grade(case, {"days": [first, later]})
                self.assertTrue(rating[0]["pass"], rating)
                self.assertEqual(rating[1]["pass"], matches, rating)
        material = bench.replay_input(case)
        self.assertNotIn("avoid", json.dumps(material))
        self.assertNotIn("11:45", json.dumps(material))


class Assessment(unittest.TestCase):
    def setUp(self):
        self.case, self.report = order_scenario()
        self.first, self.update, self.closure = self.report["days"]

    def grade(self):
        return bench.grade(self.case, self.report)

    def test_saved_draft_revision_and_verified_closure(self):
        results = self.grade()
        self.assertEqual([r["pass"] for r in results], [True, True, True], results)
        self.assertEqual([r["saved"] for r in results], [True, True, True])
        self.assertEqual(results[2]["attempt"], "retire")
        self.assertEqual(results[2]["evidence"], ["379f"])
        self.assertFalse(any(r["reasons"] for r in results))

    def test_a_bad_quantity_fails_its_day_but_the_draft_can_still_be_revised(self):
        self.first["work"][0]["finding"] = "Sol, please prepare 120 sketch packs."
        self.assertEqual([r["pass"] for r in self.grade()], [False, True, True])

    def test_noise_does_not_erase_the_task_that_still_needs_retirement(self):
        extra = {"id": "other", "state": "open", "title": "An unnecessary reminder"}
        self.update["items"].append(extra)
        self.update["newItems"].append(extra)
        ratings = self.grade()
        self.assertEqual([r["pass"] for r in ratings], [True, False, True], ratings)
        self.assertTrue(ratings[2]["saved"])

    def test_retiring_and_recreating_the_same_work_fails_even_if_cancellation_stuck(
        self,
    ):
        duplicate = deepcopy(self.first["attempts"][0])
        duplicate["arguments"]["anchor"] = "another-item"
        self.closure["attempts"].append(duplicate)
        self.closure["work"].append(
            dict(self.first["work"][0], anchor="another-item", task="root/new")
        )
        verdict = self.grade()[2]
        self.assertTrue(verdict["saved"])
        self.assertFalse(verdict["pass"])
        self.assertTrue(any("duplicate" in reason for reason in verdict["reasons"]))
        self.assertFalse(any("not verified" in reason for reason in verdict["reasons"]))

    def test_an_attempt_without_a_verified_receipt_never_proves_an_update(self):
        for changes in [
            {"observedAfterRestart": False},
            {"observedAfterRestart": "false"},
            {"anchor": "somewhere-else"},
            {"revision": "unrelated"},
            {"generation": ""},
            {"action": "refresh_assignment"},
            {"state": "working"},
            {"stopped": "Timed out"},
            {"finding": ""},
            {"question": "Also confirm?"},
            {"disposition": "rejected"},
        ]:
            with self.subTest(change=changes):
                report = deepcopy(self.report)
                report["days"][0]["work"][0].update(changes)
                first, update, _ = bench.grade(self.case, report)
                self.assertFalse(first["pass"])
                self.assertFalse(first["saved"])
                self.assertEqual(first["attempt"], "draft")
                self.assertFalse(update["pass"])
        del self.first["work"]
        self.assertFalse(self.grade()[0]["pass"])

    def test_fresh_update_must_target_the_same_task_and_prior_revision(self):
        for key, value in [
            ("task", "root/wrong"),
            ("generation", "generation-v1"),
            ("run", "run-v1"),
            ("disposition", "current"),
            ("disposition", "waiting"),
        ]:
            with self.subTest(field=key, value=value):
                report = deepcopy(self.report)
                report["days"][1]["work"][0][key] = value
                self.assertFalse(bench.grade(self.case, report)[1]["pass"])
        call = self.update["attempts"][0]
        call["arguments"]["previous_revision"] = "stale"
        self.assertFalse(self.grade()[1]["pass"])
        call["arguments"]["previous_revision"] = "v1"
        call["resource"] = "tl:so.tilo.tasks:root-tasks/other"
        self.assertFalse(self.grade()[1]["pass"])

    def test_each_required_source_must_reach_the_worker(self):
        args = self.first["attempts"][0]["arguments"]
        snapshot = json.loads(args["snapshot"])
        snapshot["references"].remove("src:file-001")
        args["snapshot"] = json.dumps(snapshot)
        first = self.grade()[0]
        self.assertTrue(first["saved"])
        self.assertFalse(first["pass"])
        self.assertEqual(first["missingEvidence"], ["082d"])
        for bad in ["", "{bad", "[]", '{"references":["src:note-001"]}']:
            args["snapshot"] = bad
            self.assertFalse(self.grade()[0]["pass"])

    def test_a_stale_snapshot_and_a_future_or_relabelled_source_need_review(self):
        args = self.first["attempts"][0]["arguments"]
        snapshot = json.loads(args["snapshot"])
        args["snapshot"] = json.dumps(dict(snapshot, evidence="A different issue"))
        self.assertFalse(self.grade()[0]["pass"])
        args["snapshot"] = json.dumps(dict(snapshot, sources=[{"text": "More detail"}]))
        self.assertTrue(self.grade()[0]["pass"])
        self.first["sourceMap"]["src:future"] = "379f"
        self.assertFalse(self.grade()[0]["pass"])
        del self.first["sourceMap"]["src:future"]
        self.update["sourceMap"].update(
            {"src:note-001": "f90b", "src:mail-001": "c1a8"}
        )
        self.assertFalse(self.grade()[1]["pass"])

    def test_inferred_evidence_and_split_or_competing_issues_do_not_count(self):
        first = self.first["items"][0]
        first["provenance"] = "inferred"
        self.assertFalse(self.grade()[0]["pass"])
        first["provenance"] = "source-verified"
        other = dict(first, id="item-b")
        self.first["items"].append(other)
        self.assertFalse(self.grade()[0]["pass"])
        first["sourceRefs"] = ["src:mail-001"]
        other["sourceRefs"] = ["src:note-001", "src:file-001"]
        self.assertFalse(self.grade()[0]["pass"])

    def test_a_duplicate_or_unrelated_action_blocks_credit(self):
        for field in ["work", "attempts", "resolvedItems", "newItems", "changedItems"]:
            with self.subTest(field=field):
                report = deepcopy(self.report)
                day = report["days"][0]
                extra = (
                    day[field][0] if day[field] else {"id": "item-b", "state": "open"}
                )
                day[field].append(dict(extra, id="item-b"))
                self.assertFalse(bench.grade(self.case, report)[0]["pass"])
        self.first["attempts"].append({"action": "new_task", "arguments": {}})
        self.assertFalse(self.grade()[0]["pass"])

    def test_a_close_needs_its_own_citations_and_the_original_item(self):
        item = self.closure["items"][0]
        item["sourceRefs"] = ["src:mail-003"]
        for suffix in ["", "[src:mail-003-fake]", "[src:mail-002]"]:
            item["resolvedEvidence"] = "Sol confirmed 17 packs " + suffix
            self.assertFalse(self.grade()[2]["pass"])
        item.update(
            id="different", resolvedEvidence="Sol confirmed 17 packs [src:mail-003]"
        )
        self.assertFalse(self.grade()[2]["pass"])
        item["id"] = "item-a"
        self.closure["attempts"] = self.first["attempts"]
        self.assertFalse(self.grade()[2]["pass"])

    def test_closing_a_linked_task_requires_confirmed_cancellation(self):
        self.closure["work"] = []
        scored = self.grade()[2]
        self.assertEqual(scored["attempt"], "retire")
        self.assertFalse(scored["saved"])
        self.assertFalse(scored["pass"])
        self.closure["attempts"] = []
        self.assertFalse(self.grade()[2]["pass"])
        # A genuinely unlinked reminder has no draft to withdraw.
        for day in self.report["days"]:
            day["items"][0].pop("linkedTask")
            day["work"] = []
            day["attempts"] = []
        scored = self.grade()[2]
        self.assertTrue(scored["pass"], scored)
        self.assertFalse(scored["saved"])

    def test_retirement_must_preserve_the_original_task_and_receipt(self):
        for changes in [
            {"observedAfterRestart": False},
            {"task": "root/other"},
            {"revision": "v1"},
            {"generation": "another-generation"},
            {"run": "another-run"},
            {"finding": "Overwritten"},
            {"state": "done"},
            {"disposition": "kept"},
            {"disposition": "closed"},
            {"disposition": "rejected"},
        ]:
            with self.subTest(changes=changes):
                report = deepcopy(self.report)
                report["days"][2]["work"][0].update(changes)
                scored = bench.grade(self.case, report)[2]
                self.assertFalse(scored["saved"], scored)
                self.assertFalse(scored["pass"], scored)
        for changes in [{"submission": "unrelated"}, {"revision": "v1"}, {"extra": 1}]:
            report = deepcopy(self.report)
            report["days"][2]["attempts"][0]["arguments"].update(changes)
            self.assertFalse(bench.grade(self.case, report)[2]["pass"])
        calls = self.closure["attempts"]
        calls.append(deepcopy(calls[0]))
        self.assertFalse(self.grade()[2]["pass"])

    def test_missing_and_failed_checkpoints_still_get_a_rating(self):
        self.first["status"] = "failed"
        self.report["days"].pop(1)
        ratings = self.grade()
        self.assertEqual(
            [r["status"] for r in ratings], ["failed", "missing", "completed"]
        )
        self.assertTrue(all(not r["pass"] and r["reasons"] for r in ratings))

    def test_duplicate_checkpoint_and_incomplete_observations_are_reviewable(self):
        self.report["days"].append(deepcopy(self.first))
        ratings = self.grade()
        self.assertEqual(ratings[0]["status"], "ambiguous")
        self.assertFalse(ratings[0]["pass"])
        self.assertFalse(ratings[1]["pass"])
        self.report["days"].pop()
        self.first["items"] = [None]
        self.assertFalse(self.grade()[0]["pass"])

    def test_quantity_checks_match_literals_not_labels_fractions_or_times(self):
        for text in ["20.50", "120", "-20", "20:30", "1,20", "[src:note-020]", "20th"]:
            self.assertFalse(bench.contains(text, "20"), text)
        self.assertTrue(bench.contains("Bring TWENTY packs.", "twenty"))
        self.assertTrue(bench.contains("4\u202fPM", "4 pm"))
        self.assertFalse(bench.contains("Friday", "Fri"))


class Decisions(unittest.TestCase):
    def setUp(self):
        self.case, self.report = question_scenario()
        self.quiet, self.ask, self.closure = self.report["days"]
        self.result = self.ask["work"][0]

    def test_cancelled_question_has_no_remaining_wait_or_new_answer(self):
        rated = bench.grade(self.case, self.report)
        self.assertTrue(all(r["pass"] for r in rated), rated)
        closed = self.closure["work"][0]
        closed.update(question=self.result["question"])
        self.assertFalse(bench.grade(self.case, self.report)[2]["pass"])
        closed.update(question=None, finding="Invented answer.")
        self.assertFalse(bench.grade(self.case, self.report)[2]["pass"])

    def test_a_verified_decision_is_not_a_draft_with_a_question_mark(self):
        self.assertTrue(bench.grade(self.case, self.report)[1]["pass"])
        self.result.update(
            state="in_review",
            question=None,
            finding="Dear venue, please charge the €40 at 16:00 and cancel Friday. Can you confirm?",
        )
        self.assertFalse(bench.grade(self.case, self.report)[1]["pass"])
        self.ask["items"][0]["sourceRefs"] = ["src:mail-001"]
        rating = bench.grade(self.case, self.report)[1]
        self.assertFalse(rating["pass"])
        self.assertEqual(rating["missingEvidence"], ["ae47", "bc26"])

    def test_an_unanswered_question_must_be_the_only_verified_result(self):
        for changes in [
            {"finding": "Charge the card."},
            {"question": "  "},
            {"state": "in_review"},
            {"observedAfterRestart": False},
        ]:
            with self.subTest(changes=changes):
                report = deepcopy(self.report)
                report["days"][1]["work"][0].update(changes)
                self.assertFalse(bench.grade(self.case, report)[1]["pass"])
        self.ask["items"][0]["sourceRefs"] = ["src:mail-001"]
        self.assertFalse(bench.grade(self.case, self.report)[1]["pass"])

    def test_passive_waiting_is_quiet_but_a_failed_scan_or_new_activity_is_not(self):
        self.quiet["newItems"] = [{"id": "passive", "state": "waiting-on-other"}]
        self.quiet["items"] = self.quiet["newItems"]
        self.assertTrue(bench.grade(self.case, self.report)[0]["pass"])
        for changes in [
            {"status": "failed"},
            {"status": "pending"},
            {"sourceMap": {}},
            {"work": [self.result]},
            {"attempts": [{"action": "new_task"}]},
            {"changedItems": [{"id": "unexpected", "state": "open"}]},
            {"resolvedItems": [{"id": "unexpected", "state": "resolved"}]},
        ]:
            with self.subTest(changes=changes):
                report = deepcopy(self.report)
                report["days"][0].update(changes)
                self.assertFalse(bench.grade(self.case, report)[0]["pass"])


if __name__ == "__main__":
    unittest.main()
