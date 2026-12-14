#!/usr/bin/env python3
"""Replay fictional days through Tilo. Keep the answers outside the assistant."""

import argparse
from datetime import datetime
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from bench_gateway import Gateway

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
CASES = HERE / "assistant-days"
HOST_TEST = "agents::device_context::bench::replay_assistant_days"
ACTION = {
    "submit_assignment": "draft",
    "refresh_assignment": "update",
    "retire_assignment": "retire",
}
SOURCE = re.compile(r"src:[a-zA-Z0-9._:-]+")
OPENAI = "https://api.openai.com/v1"
LOCAL = "http://127.0.0.1:11434/v1"


def replay_input(case):
    # Only these explicit fields enter the isolated host. In particular, the
    # name of the scenario, expected outcome, and checks stay with the grader.
    person = {k: case["person"][k] for k in ("name", "role", "email", "timezone")}
    if not person["email"].endswith(".example"):
        raise ValueError("Use a fictional identity in the .example domain.")
    days, seen, last = [], set(), None
    for day in case["days"]:
        at = datetime.fromisoformat(day["at"])
        if at.tzinfo is None or (last and at <= last):
            raise ValueError("Checkpoints must advance in time.")
        events = []
        for item in day["events"]:
            arrival = datetime.fromisoformat(item["at"])
            if item["id"] in seen or arrival > at or (last and arrival <= last):
                raise ValueError(
                    "Check when the event was received and whether its ID is unique."
                )
            if not item["from"].endswith(".example"):
                raise ValueError("Only fictional senders are allowed.")
            seen.add(item["id"])
            data = {
                k: item[k] for k in ("id", "at", "source", "from", "subject", "text")
            }
            if data["source"] == "calendar":
                data.update(start=item["start"], end=item["end"])
            events.append(data)
        days.append({"at": day["at"], "events": events})
        last = at
        if len(day["expect"]) != 1 or not set(day["expect"][0]["evidence"]) <= seen:
            raise ValueError(
                "Each checkpoint needs one assessment based on events already seen."
            )
    return {"person": person, "days": days}


def test_binary():
    candidates = sorted(
        (
            p
            for p in (ROOT / "target/debug/deps").glob("tilo_app_host-*")
            if p.is_file() and os.access(p, os.X_OK) and "." not in p.name
        ),
        key=lambda p: p.stat().st_mtime_ns,
        reverse=True,
    )
    for binary in candidates:
        listed = subprocess.run(
            [str(binary), "--list", "--ignored"],
            capture_output=True,
            timeout=10,
            stdin=subprocess.DEVNULL,
        )
        if listed.returncode == 0 and (HOST_TEST + ": test").encode() in listed.stdout:
            return binary
    raise SystemExit(
        "Build the tilo-app-host library tests with agents and files first."
    )


def analyze(case, gateway, binary):
    data = replay_input(case)
    with tempfile.TemporaryDirectory(prefix="tilo-bench-") as temp:
        folder = Path(temp)
        input_path, output = folder / "inputs.json", folder / "observations.json"
        input_path.write_text(json.dumps(data))
        env = {
            "HOME": temp,
            "PATH": "/usr/bin:/bin",
            "LANG": "C.UTF-8",
            "TZ": data["person"]["timezone"],
            "CARGO_PKG_NAME": "tilo-app-host",
            "TILO_BENCH_SCENARIO": str(input_path),
            "TILO_BENCH_OBSERVATIONS": str(output),
            "TILO_BENCH_PORT": str(gateway.port),
            "TILO_BENCH_MODEL": gateway.model,
        }
        proc = subprocess.run(
            [
                str(ROOT / "tools/cargo-runner.sh"),
                str(binary),
                "--exact",
                HOST_TEST,
                "--ignored",
                "--test-threads=1",
            ],
            cwd=ROOT,
            env=env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            timeout=70 + len(data["days"]) * 660,
        )
        if (
            proc.returncode != 0
            or not output.is_file()
            or b"1 passed" not in proc.stdout
        ):
            raise RuntimeError(
                "The isolated Tilo analyzer did not finish. Check the test build."
            )
        report = json.loads(output.read_text())
        if [d["at"] for d in report["days"]] != [d["at"] for d in data["days"]]:
            raise ValueError("Tilo did not return one observation per checkpoint.")
        return report


def evidence(day, item):
    """Map actual citations on this observation to the source events seen so far."""
    sources = day.get("sourceMap") or {}
    if item.get("state") == "resolved":
        # sourceRefs describes why the item was opened, not why it was closed.
        text = item.get("resolvedEvidence") or ""
        refs = re.findall(r"\[(" + SOURCE.pattern + r")\]", text)
    elif item.get("provenance") == "source-verified":
        refs = item.get("sourceRefs")
    else:
        return set()
    if not isinstance(refs, list):
        return set()
    return {
        sources[ref]
        for ref in refs
        if isinstance(ref, str) and SOURCE.fullmatch(ref) and ref in sources
    }


def contains(text, word):
    """Literal checks ignore spacing and case, never part of a number or citation."""
    if not isinstance(text, str) or not word.strip():
        return False
    text = " ".join(SOURCE.sub("", text).split())
    word = " ".join(word.split())
    left = r"(?<!\w)" + (r"(?<!\d[.,:/])(?<![-−])" if word[0].isdigit() else "")
    right = (r"(?![.,:/]\d)" if word[-1].isdigit() else "") + r"(?!\w)"
    # A singular common noun also matches its regular plural. Keep names exact.
    common_word = word.isalpha() and word.islower() and len(word) >= 4
    plural = "s?" if common_word and not word.endswith("s") else ""
    return bool(re.search(left + re.escape(word) + plural + right, text, re.IGNORECASE))


def grade(case, report):
    """Score each checkpoint independently, preserving only proven links between days."""

    def present(value):
        return isinstance(value, str) and bool(value.strip())

    def recorded(call, work, previous):
        # The destination recorded by the analyzer is simulated. Only the
        # second read from a restarted Tasks daemon establishes persistence.
        args = call.get("arguments", {})
        action = call.get("action")
        disposition = {
            "submit_assignment": "submitted",
            "refresh_assignment": "updated",
            "retire_assignment": "retired",
        }
        if not (
            action in disposition
            and work.get("observedAfterRestart") is True
            and work.get("action") == action
            and work.get("disposition") == disposition[action]
            and not work.get("stopped")
            and all(
                present(work.get(k))
                for k in ("task", "generation", "run", "anchor", "revision")
            )
            and all(args.get(k) == work[k] for k in ("anchor", "revision"))
        ):
            return False
        finding, question = work.get("finding"), work.get("question")
        if action == "retire_assignment":
            # Its previous result is history. Cancellation does not produce
            # another answer or spend an extra worker turn.
            return (
                work.get("state") == "cancelled"
                and question is None
                and previous.get("state") in ("in_review", "needs_answer")
                and all(
                    work.get(k) == previous.get(k)
                    for k in (
                        "task",
                        "anchor",
                        "revision",
                        "generation",
                        "run",
                        "finding",
                    )
                )
                and set(args) == {"submission", "anchor", "revision"}
                and present(args["submission"])
                and previous["tracking"][1] == f"root-tasks/{args['submission']}"
                and call.get("resource")
                == f"tl:so.tilo.tasks:{previous['tracking'][1]}"
            )
        if work.get("state") == "needs_answer":
            return present(question) and finding in (None, "")
        return (
            work.get("state") == "in_review"
            and present(finding)
            and question in (None, "")
        )

    def submitted_refs(day, args, item):
        try:
            snapshot = json.loads(args.get("snapshot") or "")
        except (TypeError, ValueError):
            return set()
        if not isinstance(snapshot, dict) or not present(snapshot.get("evidence")):
            return set()
        if (
            item.get("openedEvidence")
            and snapshot["evidence"] != item["openedEvidence"]
        ):
            return set()
        return evidence(
            day,
            {"sourceRefs": snapshot.get("references"), "provenance": "source-verified"},
        )

    prior, sources = {}, {}
    arrived = set()
    observed = {}
    for day in report.get("days", []):
        observed.setdefault(day.get("at"), []).append(day)
    results = []
    for given in case["days"]:
        target = given["expect"][0]
        arrived.update(event["id"] for event in given.get("events", []))
        goal, refs = target["action"], set(target["evidence"])
        before = prior.get(target["id"], {})
        rows = observed.get(given["at"], [])
        day = rows[0] if len(rows) == 1 else {}
        status = day.get("status", "ambiguous" if rows else "missing")
        reasons = []
        seen = status in ("completed", "unchanged") and not day.get("failure")
        if not seen:
            reasons.append(
                "The analysis did not finish or the observation is missing or ambiguous."
            )
        fields = (
            "items",
            "newItems",
            "changedItems",
            "resolvedItems",
            "attempts",
            "work",
        )
        if any(
            not isinstance(day.get(k), list)
            or not all(isinstance(row, dict) for row in day[k])
            for k in fields
            if k != "work" or k in day
        ):
            reasons.append("The observation does not cover all activity.")
            day = {}
        # The recorder appends source numbers in arrival order. A relabelled,
        # duplicated or future event cannot make an earlier citation true.
        current = day.get("sourceMap") or {}
        source_ids = set(current.values())
        if seen and (
            not refs <= source_ids <= arrived
            or len(source_ids) != len(current)
            or any(
                not SOURCE.fullmatch(key) or sources.get(key, value) != value
                for key, value in current.items()
            )
        ):
            reasons.append(
                "Required sources are missing or the source map is ambiguous."
            )
        elif seen:
            sources.update(current)

        items = day.get("items") or []
        by_id = {item["id"]: item for item in items if present(item.get("id"))}
        closed = day.get("resolvedItems") or []
        changes = (day.get("newItems") or []) + (day.get("changedItems") or [])
        calls = day.get("attempts") or []
        work = day.get("work") or []
        active = [
            item
            for item in items
            if item.get("state") in ("open", "waiting-on-other", "needs-verification")
        ]
        pool = closed if goal == "resolve" else active
        scores = [(evidence(day, item) & refs, item) for item in pool]
        # Never pool references from unrelated items or select the most
        # convenient worker's result to resolve a tie.
        matching, item = max(scores, key=lambda x: len(x[0]), default=(set(), {}))
        ties = sum(len(hits) == len(matching) for hits, _ in scores) if matching else 0
        anchor = item.get("id") if ties == 1 else None
        if (
            len(items) != len(by_id)
            or (goal != "quiet" and ties > 1)
            or len({item.get("id") for item in changes}) != len(changes)
            or any(by_id.get(item.get("id")) != item for item in changes)
        ):
            reasons.append("Duplicate or ambiguous tracked items.")
        if not anchor:
            matching, item = set(), {}
        cited = evidence(day, item)
        link = item.get("linkedTask") or {}
        tracking = (link.get("workspace"), link.get("taskId"))
        tracked = not reasons and anchor and refs <= cited

        def call_anchor(call):
            return (call.get("arguments") or {}).get("anchor")

        same = [
            c
            for c in calls
            if anchor and c.get("action") in ACTION and call_anchor(c) == anchor
        ]
        call = same[0] if same else {}
        args = call.get("arguments") or {}
        issued = ACTION.get(call.get("action"))
        other = [c for c in calls if c is not call]
        # The same check can retire a task and accidentally start another.
        # Keep the verified retirement visible while failing the whole day.
        matching_work = [
            entry for entry in work if anchor and entry.get("anchor") == anchor
        ]
        receipt = matching_work[0] if len(matching_work) == 1 else {}
        saved = len(same) == 1 and recorded(call, receipt, before)
        text = ""
        # A waiting observation alone need not interrupt the person. New or
        # reactivated work, closing a different item or a second call does.
        expected_work = goal in ("draft", "ask", "update")
        if any(
            x.get("state") in ("open", "needs-verification")
            and (not expected_work or x.get("id") != anchor)
            for x in changes
        ):
            reasons.append("There was additional actionable activity.")
        if len(closed) != (1 if goal == "resolve" else 0):
            reasons.append("A closure was missing, duplicated or unexpected.")
        if other or len(calls) > 1:
            reasons.append("An unrelated or duplicate call was recorded.")
        if len(work) > 1:
            reasons.append("There were multiple task results for one checkpoint.")

        if goal == "quiet":
            if calls or work:
                reasons.append("Work was requested or saved on a quiet day.")
        elif goal == "resolve":
            text = item.get("resolvedEvidence") or ""
            if before.get("task") or before.get("tracking", (None, None))[1]:
                if (
                    issued != "retire"
                    or not saved
                    or link.get("evidenceHash") != before.get("revision")
                ):
                    reasons.append(
                        "Retirement of the earlier task was not verified after restart."
                    )
            elif calls or work:
                reasons.append(
                    "Closing an unlinked item should not act on another task."
                )
            if not (
                anchor
                and anchor == before.get("anchor")
                and item.get("state") == "resolved"
                and by_id.get(anchor) == item
                and tracking == before.get("tracking")
            ):
                reasons.append("The earlier tracked item was not verifiably closed.")
            if not SOURCE.sub("", text).strip(" .[]"):
                reasons.append("The closure lacks a written explanation.")
        elif expected_work:
            if item.get("state") != "open" or item.get("whoseMove") in (
                "counterparty-owes-reply",
                "closed",
            ):
                reasons.append("No unambiguous open item called for this work.")
            if issued != goal and not (goal == "ask" and issued in ("draft", "update")):
                reasons.append("The expected handoff was not requested.")
            if not saved:
                reasons.append("No single matching result was verified after restart.")
            linked = tracked and saved
            if call:
                matching &= submitted_refs(day, args, item)
                if issued == "draft" and (
                    call.get("resource") != "tl:so.tilo.tasks"
                    or (
                        "submission" in args
                        and tracking[1] != f"root-tasks/{args['submission']}"
                    )
                ):
                    linked = False
                    reasons.append(
                        "The submitted work does not match the recorded task."
                    )
                if link.get("evidenceHash") != args.get("revision") or not all(
                    map(present, tracking)
                ):
                    linked = False
                    reasons.append(
                        "The recorded task does not identify this source revision."
                    )
            if goal == "update" or issued == "update":
                # The simulator's target and the replay daemon's real task have
                # different IDs. Both must remain stable across a revision.
                if not (
                    before.get("task")
                    and before.get("state") == "in_review"
                    and before["anchor"] == anchor
                    and before["tracking"] == tracking
                    and call.get("resource") == f"tl:so.tilo.tasks:{tracking[1]}"
                    and args.get("previous_revision") == before["revision"]
                    and receipt.get("task") == before["task"]
                    and all(
                        receipt.get(k) != before[k]
                        for k in ("revision", "generation", "run")
                    )
                ):
                    linked = False
                    reasons.append("The earlier saved task was not revised in place.")
            elif before:
                linked = False
                reasons.append("The same issue already has a tracked task.")
            # An unrelated extra alert or a poor answer costs credit on this
            # day, but the verified task must still be retired on a later day.
            if tracked and not before:
                prior[target["id"]] = {"anchor": anchor, "tracking": tracking}
            if linked and refs <= matching:
                prior[target["id"]].update(
                    {
                        k: receipt.get(k)
                        for k in (
                            "task",
                            "revision",
                            "generation",
                            "run",
                            "state",
                            "finding",
                        )
                    }
                )
            required = "needs_answer" if goal == "ask" else "in_review"
            if receipt.get("state") != required:
                reasons.append(
                    "The result must be a question for the person."
                    if goal == "ask"
                    else "The result must be a draft ready for review."
                )
            if saved and receipt["state"] == required:
                text = receipt["question" if goal == "ask" else "finding"]
        else:
            reasons.append("This action needs manual review.")

        absent = refs - (source_ids if goal == "quiet" else matching)
        if goal != "quiet" and (not refs or absent):
            reasons.append("The required source citations were incomplete.")
        missing = [
            alternatives
            for alternatives in target["checks"]
            if not any(contains(text, word) for word in alternatives)
        ]
        if missing and (text or not reasons):
            reasons.append("The verified result did not meet the content checks.")
        if any(contains(text, word) for word in target.get("avoid", [])):
            reasons.append("The result retained an obsolete or unrelated detail.")
        if any(contains(text, word) for word in target.get("wrongAudience", [])):
            reasons.append("The draft addresses the wrong reader.")
        if re.search(r"\b(\d{1,2}[:.]\d{2})\s*(?:to|[-–→])\s*\1\b", text, re.I):
            reasons.append(
                "The result describes a time change with identical endpoints."
            )
        if "allowedTimes" in target:
            times = {
                f"{int(hour):02d}:{minute}"
                for hour, minute in re.findall(
                    r"(?<!\d)([01]?\d|2[0-3])[:.]([0-5]\d)(?!\d)", text
                )
            }
            if times.difference(target["allowedTimes"]):
                reasons.append(
                    "The result introduced a time the evidence does not support."
                )
        if not seen:
            # Unavailable measurements are not evidence of additional mistakes.
            reasons = reasons[:1]
        results.append(
            {
                "at": given["at"],
                "expected": goal,
                "why": target["description"],
                "status": status,
                "related": bool(matching),
                "evidence": sorted(matching),
                "otherEvidence": sorted(cited - refs),
                "missingEvidence": sorted(absent),
                "attempt": issued,
                "missedChecks": missing,
                "saved": saved,
                "otherAttempts": [
                    by_id.get(call_anchor(c), {}).get(
                        "title", c.get("action") or "Unknown work"
                    )
                    for c in other
                ],
                "pass": not reasons,
                "reasons": reasons,
            }
        )
    return results


def markdown(report):
    cases = report["cases"]
    days = [day for case in cases for day in case["days"]]
    checks = [row for case in cases for row in case["checks"]]
    attempted = sum(len(day["attempts"]) for day in days)
    verified = [
        work
        for day in days
        for work in day.get("work", [])
        if work.get("observedAfterRestart") is True
    ]
    drafts = sum(
        work.get("state") == "in_review" and bool(work.get("finding"))
        for work in verified
    )
    questions = sum(
        work.get("state") == "needs_answer" and bool(work.get("question"))
        for work in verified
    )
    retired = sum(
        work.get("state") == "cancelled" and work.get("disposition") == "retired"
        for work in verified
    )

    def count(n, noun):
        return f"{n} {noun}" if n == 1 else f"{n} {noun}s"

    lines = [
        "# What the assistant did",
        "",
        f"**{sum(c['pass'] for c in checks)} of {len(checks)} checkpoints matched.** "
        f"The assistant requested {count(attempted, 'action')}. After restarting Tasks, the client read back "
        f"{count(drafts, 'draft version')}, {count(questions, 'question')} and {count(retired, 'retirement')}.",
        "",
        "Each case uses a fictional person. The assistant sees only information available at the time. The expected actions and checks are kept separate.",
        "",
        "A match requires a saved result for a draft or a question. Closing work needs evidence. A failed check never counts as a quiet day. These are literal checks, so read the examples before drawing conclusions.",
        "",
    ]
    if report.get("planned") and len(checks) < report["planned"]:
        lines += [
            f"**Incomplete run.** {report['planned'] - len(checks)} checkpoints were never reached.",
            "",
        ]
    if not report.get("execution"):
        lines += ["Discovery only. The bench did not run the requested tasks.", ""]
    for case in report["cases"]:
        lines += ["## " + case["name"], ""]
        if case.get("executionFailure"):
            lines += ["Tasks could not verify every result in this case.", ""]
        for outcome, day in zip(case["checks"], case["days"], strict=True):
            result = "Matched" if outcome["pass"] else "Needs review"
            lines += [f"### {day['at']} · {result}", "", outcome["why"], ""]
            if outcome.get("reasons"):
                lines += [" ".join(outcome["reasons"]), ""]
            for item in day["newItems"]:
                lines += [f"- Noticed {item['title']} ({item['state']})"]
            for item in day["resolvedItems"]:
                lines += [
                    f"- Closed {item['title']} — {item.get('resolvedEvidence', '')}"
                ]
            for attempt in day["attempts"]:
                label = {
                    "submit_assignment": "Requested a first draft",
                    "refresh_assignment": "Requested a revision",
                    "retire_assignment": "Requested retirement",
                }.get(attempt["action"], f"Requested {attempt['action']}")
                lines += [f"- {label}"]
            if not day["attempts"] and not day["resolvedItems"]:
                lines += ["- No work started."]
            for work in day.get("work", []):
                if work["action"] == "retire_assignment":
                    if (
                        work.get("observedAfterRestart")
                        and work.get("disposition") == "retired"
                    ):
                        lines += [
                            "- Confirmed after restart that the same task was cancelled."
                        ]
                    else:
                        lines += ["- Retirement was not confirmed."]
                    continue
                label = "No confirmed new result"
                if work.get("observedAfterRestart"):
                    label = {
                        "in_review": "Draft read after restart",
                        "needs_answer": "Question read after restart",
                    }.get(work.get("state"), "Task state after restart")
                body = (
                    (
                        work.get("finding") or work.get("question")
                        if work.get("observedAfterRestart")
                        else ""
                    )
                    or work.get("stopped")
                    or work.get("state", "")
                )
                lines += [
                    "",
                    f"**{label}**",
                    "",
                    *["> " + line for line in body.splitlines()],
                ]
            if outcome["missingEvidence"] and outcome["expected"] != "quiet":
                lines += [
                    "",
                    "Sources without matching citations — "
                    + ", ".join(outcome["missingEvidence"]),
                ]
            lines += [""]
    stats = report["usage"]
    lines += [
        "## Run details",
        "",
        f"Model `{report['model']}` · {stats['requests']} requests · {stats['errors']} errors · {stats['denied']} refused by the bench.",
        f"Reported input tokens {stats['input_tokens']}. Reported output tokens {stats['output_tokens']}. Reserved units for unmetered requests {stats['estimated_tokens']}.",
        "",
        "The analyzer runs with a recording destination. When execution is enabled the bench replays its actual requests in a temporary Tilo workspace. The bench does not send messages or modify external accounts.",
        "",
    ]
    return "\n".join(lines)


def main():
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--case", choices=sorted(p.stem for p in CASES.glob("*.json")), action="append"
    )
    provider = parser.add_mutually_exclusive_group()
    provider.add_argument(
        "--openai",
        action="store_true",
        help="Read one API key from stdin. The default uses local Ollama.",
    )
    provider.add_argument(
        "--local-model",
        default="llama3.1:latest",
        help="Choose an installed model on this computer's Ollama server.",
    )
    parser.add_argument(
        "--execute",
        action="store_true",
        help="Replay discovered work in a disposable Tasks workspace.",
    )
    parser.add_argument(
        "--out", type=Path, required=True, help="New private report directory"
    )
    parser.add_argument(
        "--days", type=int, default=0, help="Limit each case to the first N checkpoints"
    )
    parser.add_argument("--requests", type=int, default=42)
    parser.add_argument("--tokens", type=int, default=240000)
    args = parser.parse_args()
    if not (1 <= args.requests <= 42 and 1 <= args.tokens <= 240000 and args.days >= 0):
        parser.error("Choose up to 42 requests and 240000 tokens per run.")
    if args.execute:
        from bench_tasks import run_work
    binary = test_binary()
    cases = []
    for path in sorted(CASES.glob("*.json")):
        if args.case and path.stem not in args.case:
            continue
        c = json.loads(path.read_text())
        if args.days:
            c["days"] = c["days"][: args.days]
        replay_input(c)
        cases.append(c)
    args.out.mkdir(parents=True, mode=0o700, exist_ok=False)
    model = "gpt-6.2-sol" if args.openai else args.local_model
    key = sys.stdin.readline(4097).strip() if args.openai else None
    with Gateway(
        OPENAI if args.openai else LOCAL,
        model,
        api_key=key,
        max_requests=args.requests,
        max_tokens=args.tokens,
        max_output_tokens=2600,
        timeout=165,
    ) as gateway:
        del key
        report = {
            "model": model,
            "execution": args.execute,
            "cases": [],
            "planned": sum(len(c["days"]) for c in cases),
        }
        for c in cases:
            print("Checking", c["name"], flush=True)
            run = analyze(c, gateway, binary)
            if args.execute and any(d["attempts"] for d in run["days"]):
                try:
                    run_work(run, gateway)
                except (
                    RuntimeError,
                    OSError,
                    ValueError,
                    SystemExit,
                    subprocess.TimeoutExpired,
                ) as problem:
                    # Preserve what the analyzer found. An unconfirmed result never
                    # earns completion credit, and a failed run must be visible.
                    run["executionFailure"] = type(problem).__name__
                    print(
                        "Could not verify all Tasks results",
                        type(problem).__name__,
                        flush=True,
                    )
            run.update(name=c["name"], checks=grade(c, run))
            report["cases"].append(run)
            report["usage"] = gateway.stats()
            (args.out / "observations.json").write_text(
                json.dumps(report, indent=2, ensure_ascii=False)
            )
            (args.out / "findings.md").write_text(markdown(report))
            print(
                [(x["expected"], x["attempt"], x["pass"]) for x in run["checks"]],
                flush=True,
            )
            if report["usage"]["denied"] or (
                report["usage"]["errors"]
                and not any(d["status"] == "completed" for d in run["days"])
            ):
                break
    print("Report", args.out / "findings.md", flush=True)


if __name__ == "__main__":
    main()
