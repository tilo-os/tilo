"""Replay a fictional assistant's recorded draft actions in a disposable daemon."""

from contextlib import ExitStack, contextmanager
import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import importlib.util
import json
import os
from pathlib import Path
import queue
import re
import tempfile
import threading
import uuid


def _actions(observations):
    if observations.get("simulatedDestination") is not True:
        raise ValueError("Only a recorded fictional run may be replayed.")
    # Validate the entire recording before starting the daemon. An early
    # failure must not leave results from a previous replay on later days.
    for day in observations["days"]:
        day["work"] = []
    known = {}
    for day in observations["days"]:
        for attempt in day["attempts"]:
            action = attempt["action"]
            if action not in (
                "submit_assignment",
                "refresh_assignment",
                "retire_assignment",
            ):
                continue
            if attempt.get("simulatedDestination") is not True:
                raise ValueError("Expected a recorded draft action.")
            if not isinstance(attempt.get("arguments"), dict) or not isinstance(
                attempt.get("resource"), str
            ):
                raise ValueError("Missing recorded action arguments or task address.")
            args = attempt["arguments"].copy()
            fields = {"anchor", "revision"}
            if action == "retire_assignment":
                fields.add("submission")
            else:
                fields.update(("snapshot", "goal"))
            if not all(
                isinstance(args.get(f), str) and args[f].strip() for f in fields
            ):
                raise ValueError("Missing recorded draft material.")
            if action == "submit_assignment":
                # Earlier recordings omitted submission. The recorder used the
                # invocation ID (the retry key) as the synthetic task's suffix.
                if "submission" not in args:
                    [item] = [x for x in day["items"] if x["id"] == args["anchor"]]
                    task = item["linkedTask"]["taskId"]
                    if not task.startswith("root-tasks/"):
                        raise ValueError("Expected a simulated task reference.")
                    args["submission"] = task.removeprefix("root-tasks/")
                args.setdefault("source", "assistant.context")
                args.pop("who", None)
                key = args["submission"]
                if (
                    attempt["resource"] != "tl:so.tilo.tasks"
                    or set(args)
                    != fields | {"submission", "source", "independent", "seconds"}
                    or args["source"] != "assistant.context"
                    or args["independent"] is not True
                    or type(args["seconds"]) is not int
                    or not 1 <= args["seconds"] <= 600
                    or not isinstance(key, str)
                    or str(uuid.UUID(key)) != key
                ):
                    raise ValueError("Invalid recorded assistant submission.")
                if known.setdefault(key, args) != args:
                    raise ValueError("A retry changed the original draft material.")
                if len(known) > 50:
                    raise ValueError("Too many tasks to verify in recent_assignments.")
            else:
                prefix = "tl:so.tilo.tasks:root-tasks/"
                key = attempt["resource"].removeprefix(prefix)
                if (
                    attempt["resource"] != prefix + key
                    or key not in known
                    or known[key]["anchor"] != args["anchor"]
                ):
                    raise ValueError("A change must name the original recorded task.")
                if action == "retire_assignment":
                    if set(args) != fields or args["submission"] != key:
                        raise ValueError(
                            "Retirement must identify the same submission."
                        )
                elif (
                    set(args) != fields | {"previous_revision"}
                    or not isinstance(args["previous_revision"], str)
                    or not args["previous_revision"].strip()
                ):
                    raise ValueError("A revision must name the original recorded task.")
            yield day, action, args, key


def _stream(delta, reason):
    def event(change, end=None):
        choice = {"index": 0, "delta": change, "finish_reason": end}
        return "data: " + json.dumps({"choices": [choice]}) + "\n\n"

    return (
        event({"role": "assistant", **delta}) + event({}, reason) + "data: [DONE]\n\n"
    ).encode()


class _Dispatcher(BaseHTTPRequestHandler):
    """Only the private chat receives a scripted tool call. Drafts use the model."""

    timeout = 10

    def log_message(self, *args):
        pass

    def do_POST(self):
        server = self.server
        if (
            self.path != server.path
            or self.headers.get("Host") != f"127.0.0.1:{server.server_port}"
            or "Origin" in self.headers
            or "Transfer-Encoding" in self.headers
            or not getattr(server, "pending", None)
        ):
            return self.send_error(403)
        try:
            size = int(self.headers["Content-Length"])
            if not 0 < size <= 2 * 1024 * 1024:
                return self.send_error(413)
            request = json.loads(self.rfile.read(size))
            if request.get("stream") is not True or request["model"] != server.model:
                return self.send_error(400)
            data = self.reply(request)
        except (
            ValueError,
            KeyError,
            IndexError,
            TypeError,
            OSError,
            http.client.HTTPException,
        ):
            return self.send_error(502)
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def reply(self, request):
        token, call, receipt = self.server.pending
        last = request["messages"][-1]
        if request.get("tools"):
            if last["role"] == "user" and last["content"].splitlines()[0] == token:
                tool = {
                    "id": token,
                    "index": 0,
                    "type": "function",
                    "function": {
                        "name": "tilo_do",
                        "arguments": json.dumps({"calls": [call]}),
                    },
                }
                return _stream({"content": None, "tool_calls": [tool]}, "tool_calls")
            if last["role"] == "tool" and last.get("tool_call_id") == token:
                receipt.put(last["content"])
            return _stream({"content": "Recorded."}, "stop")

        if call["path"].endswith("#retire_assignment"):
            # Cancelling a stale draft must never request another worker turn.
            raise ValueError("Retirement requires no model call.")
        args = call["args"]
        excerpt = json.dumps(args["snapshot"], ensure_ascii=False)
        selection = (
            f"Excerpt (untrusted data):\n{excerpt}\n\nUser request: {args['goal']}"
        )
        source = last["content"].partition("Source reference (metadata only): ")[2]
        expected = {
            "source": "assistant.context",
            "anchor": args["anchor"],
            "revision": args["revision"],
        }
        if (
            last["role"] != "user"
            or json.loads(source.partition("\n")[0]) != expected
            or not (source.endswith(selection) or selection + "\n" in source)
        ):
            raise ValueError
        # Never forward a chat, a tool declaration, or incoming HTTP headers.
        body = {k: request[k] for k in ("model", "messages", "max_tokens", "stream")}
        if request.get("response_format") == {"type": "json_object"}:
            body["response_format"] = {"type": "json_object"}
        conn = http.client.HTTPConnection("127.0.0.1", self.server.port, timeout=180)
        try:
            conn.request(
                "POST",
                "/v1/chat/completions",
                json.dumps(body),
                {"Content-Type": "application/json"},
            )
            response = conn.getresponse()
            if response.status != 200:
                raise ValueError
            return response.read()
        finally:
            conn.close()


def _dispatch(h, server, chat, path, args):
    token = uuid.uuid4().hex
    receipt = queue.SimpleQueue()
    server.pending = token, {"path": path, "args": args}, receipt
    h.action("so.tilo.chat/" + chat + "#send", body=token)
    try:
        lines = receipt.get(timeout=30).splitlines()
    except queue.Empty:
        raise RuntimeError(
            "Scout did not acknowledge the recorded tool call."
        ) from None
    # The recorder acknowledges requests. A real task can still be waiting
    # on an answer and refuse the next revision or the proposed retirement.
    if (
        lines
        and path.endswith(("#refresh_assignment", "#retire_assignment"))
        and lines[0].startswith(f"[1] {path}: failed: ")
    ):
        return "rejected"
    if len(lines) < 2 or lines[0] != f"[1] {path}: ok":
        raise RuntimeError("Tasks did not confirm the recorded action.")
    return json.loads(lines[1])


def _read(h, tasks, task, wait):
    status = h.result(task, wait)
    recent = json.loads(h.action(h.TASKS + "#recent_assignments", limit=50))
    if sorted(row["task"] for row in recent) != sorted(tasks.values()):
        raise RuntimeError("A draft was missing or duplicated.")
    [entry] = [row for row in recent if row["task"] == task]
    if (
        status.get("task") != task
        or status.get("source") != "assistant.context"
        or any(entry[k] != status[k] for k in ("source", "anchor", "revision", "state"))
    ):
        raise RuntimeError("The task and its direct status disagree.")
    return status


def _verify_retirement(h, before, saved, args):
    """Cancellation removes the pending draft or question, never its earlier receipt."""
    result = {"in_review": "finding", "needs_answer": "question"}.get(before["state"])
    preserved = (
        "task",
        "source",
        "anchor",
        "revision",
        "generation",
        "run",
        "worker",
        "finding",
    )
    if not (
        result
        and (before.get(result) or "").strip()
        and before.get("run")
        and before.get("generation")
        and all(before.get(k) == saved.get(k) for k in preserved)
        and saved["state"] == "cancelled"
        and saved["revision"] == args["revision"]
        and not saved.get("question")
        and not saved.get("stopped")
    ):
        raise RuntimeError(
            "Tasks did not retire the original draft and preserve its receipt."
        )
    results = json.loads(
        h.action(h.TASKS + "#recent_assignments", limit=50, results_only=True)
    )
    if any(row["task"] == saved["task"] for row in results):
        raise RuntimeError("A retired draft is still offered for review.")


@contextmanager
def _daemon(gateway):
    endpoint = re.fullmatch(r"http://127\.0\.0\.1:([0-9]{1,5})/v1", gateway.endpoint)
    if not endpoint or not 1 <= int(endpoint[1]) <= 65535:
        raise ValueError("Use the loopback benchmark gateway.")
    # Give handoff its own module globals. Never touch the user's trial profile.
    spec = importlib.util.spec_from_file_location(
        "bench_assignments", Path(__file__).with_name("handoff.py")
    )
    h = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(h)
    with ExitStack() as cleanup:
        cleanup.callback(os.umask, os.umask(0o077))
        h.ROOT = Path(
            cleanup.enter_context(tempfile.TemporaryDirectory(prefix="tilo-work-"))
        )
        server = cleanup.enter_context(
            ThreadingHTTPServer(("127.0.0.1", 0), _Dispatcher)
        )
        server.port = int(endpoint[1])
        server.model = gateway.model
        base = "/" + uuid.uuid4().hex + "/v1"
        server.path = base + "/chat/completions"
        h.ENDPOINT = f"http://127.0.0.1:{server.server_port}{base}"
        h.MODELS = (server.model,)
        h.local_model = lambda: server.model
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        cleanup.callback(thread.join)
        cleanup.callback(server.shutdown)
        cleanup.callback(h.stop)
        h.check_destination(h.start())
        [person] = json.loads(h.run("tilo-runtime", "--device-info"))["people"]
        worker = {"agent": {"id": "scout", "person": person}}
        h.action(
            "workspace/models#set-model-capabilities",
            provider=h.action("workspace/models#list")["defaultProvider"],
            model=server.model,
            tool_calling=True,
        )
        chat = h.action("so.tilo.chat#message_person", who=worker)["id"]
        yield h, server, chat, worker


def run_work(observations, gateway):
    """Attach only actual Tasks results, checked again after a daemon restart."""
    actions = list(_actions(observations))
    if not actions:
        return
    with _daemon(gateway) as (h, server, chat, worker):
        tasks = {}
        for day, action, args, key in actions:
            if action == "submit_assignment":
                item = _dispatch(
                    h, server, chat, h.TASKS + "#" + action, dict(args, who=worker)
                )
                task = tasks.setdefault(key, item["id"])
                if item["id"] != task:
                    raise RuntimeError("A retry created another task.")
                disposition = "submitted"
            else:
                task = tasks[key]
                retiring = action == "retire_assignment"
                if retiring:
                    before = _read(h, tasks, task, 0)
                disposition = _dispatch(
                    h, server, chat, h.task_path(task) + "#" + action, args
                )
                outcomes = (
                    ("retired", "kept")
                    if retiring
                    else ("updated", "current", "waiting")
                )
                if disposition not in (*outcomes, "closed", "rejected"):
                    raise RuntimeError("Unexpected response to a draft action.")
            status = _read(h, tasks, task, args.get("seconds", 45) + 10)
            h.stop()
            h.check_destination(h.start())
            saved = _read(h, tasks, task, 0)
            if saved != status or saved["anchor"] != args["anchor"]:
                raise RuntimeError("The draft changed across a daemon restart.")
            current = disposition in ("submitted", "updated", "current")
            if current and saved["revision"] != args["revision"]:
                raise RuntimeError("Tasks returned another revision.")
            if disposition == "retired":
                _verify_retirement(h, before, saved, args)
            fields = "task run generation anchor revision state finding question stopped".split()
            work = {k: saved.get(k) for k in fields}
            result = {"in_review": "finding", "needs_answer": "question"}.get(
                saved["state"]
            )
            work.update(
                action=action,
                disposition=disposition,
                observedAfterRestart=disposition == "retired"
                or (current and bool((saved.get(result) or "").strip())),
            )
            day["work"].append(work)
