#!/usr/bin/env python3
"""Exercise Tilo's real handoff actions with a private, local development profile."""

import argparse
import fcntl
import hashlib
import http.client
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time
import uuid

REPO = Path(__file__).resolve().parents[3]
BIN = REPO / "target" / "debug"
ROOT = REPO / "target" / "local-handoff"
MODELS = ("deepseek-r1:32b", "llama3.1:latest")
ENDPOINT = "http://127.0.0.1:11434/v1"
TASKS = "so.tilo.tasks"
# A workspace with *no rows* falls back to the store. Keep its row explicitly disabled.
OWNER_KEY = next(
    line.partition("=")[2]
    for line in (REPO / "os/publication.env").read_text().splitlines()
    if line.startswith("TILO_OFFICIAL_REGISTRY_OWNER_PUBKEY=")
)
OFFLINE = f'''[[registry]]
name = "Tilo main"
base_url = "https://apps.tilo.so"
owner_pubkey_hex = "{OWNER_KEY}"
enabled = false
'''


def environment(root):
    return {
        "HOME": str(root / "home"),
        "LANG": "C.UTF-8",
        "PATH": f"{BIN}:/usr/bin:/bin",
        "XDG_RUNTIME_DIR": str(root / "run"),
        "TILO_STORE_CONFIG_DIR": str(root / "state/profile"),
        "TILO_RUNTIME_PROFILE": str(root / "state/profile"),
        "TILO_IDENTITY_ROOT": str(root / "state" / "identity"),
        "TILO_LAN_NETWORKS": "none",
        "TILO_RELAY": "none",
        "TILO_WORKSPACES_LOCAL": "1",
    }


def run(binary, *args, data=""):
    result = subprocess.run(
        [str(BIN / binary), *args],
        cwd=REPO,
        env=environment(ROOT),
        text=True,
        input=data,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        timeout=100,
    )
    if result.returncode:
        raise SystemExit(result.stderr.strip() or f"{binary} failed")
    return result.stdout


def action(path, **args):
    # Pass the exact selection over stdin. Even embedded newlines survive, and
    # the selection never appears in the command line of the child process.
    raw = run(
        "tilo",
        "--json",
        "do",
        "-",
        "--wait=15000",
        data=json.dumps([{"path": path, "args": args}]),
    )
    response = json.loads(raw)
    steps = response.get("steps", [])
    if (
        response.get("status") != "ok"
        or len(steps) != 1
        or steps[0].get("status") != "ok"
    ):
        raise SystemExit(
            f"{path} has no confirmed result. Check the task before retrying."
        )
    return steps[0].get("result")


def local_model():
    conn = http.client.HTTPConnection("127.0.0.1", 11434, timeout=5)
    try:
        conn.request("GET", "/api/tags")
        installed = {m["name"] for m in json.load(conn.getresponse())["models"]}
    finally:
        conn.close()
    for model in MODELS:
        if model in installed:
            return model
    raise SystemExit(
        "This trial requires an installed local Ollama model, deepseek-r1:32b or llama3.1:latest."
    )


def initialize():
    """One development device. All identities, providers and tasks live in Tilo."""
    model = local_model()
    providers = action("workspace/models#list")["providers"]
    if any(p["endpoint"] != ENDPOINT for p in providers) or len(providers) > 1:
        raise SystemExit(
            "A different provider was found in the local trial. No material was submitted."
        )
    local = (
        providers[0]
        if providers
        else action(
            "workspace/models#add-provider",
            name="Local",
            protocol="open-ai-compatible",
            endpoint=ENDPOINT,
        )
    )
    if not any(row["id"] == model for row in local["models"]):
        action("workspace/models#add-model", provider=local["id"], model=model)
    action("workspace/models#set-default", provider=local["id"], model=model)
    # Select the governance action by id, independent of the workspace's
    # display name. The agent roster also publishes actions under Agents.
    rows = json.loads(run("tilo", "--json", "ls", "workspace"))["rows"]
    addresses = [row["path"] for row in rows if row.get("id", "").endswith("/agents")]
    if len(addresses) != 1:
        raise SystemExit("Could not identify one workspace for this trial.")
    agents = json.loads(run("tilo", "--json", "read", "workspace/Agents"))[
        "fields"
    ].get("agents", {})
    existing = set(
        agents if isinstance(agents, dict) else (row["id"] for row in agents)
    )
    for worker in ("scout", "critic"):
        if worker not in existing:
            action(addresses[0] + "#create", id=worker, name=worker.title())
    return model


def start():
    os.umask(0o077)
    if not all(
        (BIN / name).is_file() for name in ("tilo", "tilo-local", "tilo-runtime")
    ):
        raise SystemExit(
            "Build tilo, tilo-local and tilo-runtime first. See the adjacent README."
        )
    state = ROOT / "state"
    profile = state / "profile"
    ROOT.mkdir(mode=0o700, exist_ok=True)
    if (
        ROOT.is_symlink()
        or ROOT.stat().st_uid != os.getuid()
        or ROOT.stat().st_mode & 0o077
    ):
        raise SystemExit("The trial directory must be private and owned by this user.")
    with (ROOT / "startup.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if not state.exists():
            profile.mkdir(parents=True)
            (profile / "registries.toml").write_text(OFFLINE)
        if (profile / "registries.toml").read_text() != OFFLINE:
            raise SystemExit(
                "The trial profile has a different registry configuration."
            )
        for folder in ("home", "run"):
            (ROOT / folder).mkdir(exist_ok=True)
        run("tilo-local", "daemon", "--no-build", "--state", str(state))
        marker = ROOT / "ready"
        if not marker.exists():
            try:
                marker.write_text(initialize())
            except BaseException:
                stop()
                raise
        return marker.read_text()


def check_destination(model):
    # A previous successful setup does not authorize a new provider.
    config = action("workspace/models#list")
    providers = config["providers"]
    if len(providers) == 1:
        local = providers[0]
        if (
            model in MODELS
            and local["enabled"]
            and local["endpoint"] == ENDPOINT
            and local.get("defaultModel") == model
            and config.get("defaultProvider") == local["id"]
        ):
            return
    raise SystemExit("The model configuration changed. No material was submitted.")


def task_path(task_id):
    if not re.fullmatch(r"root-[a-z0-9-]+/[a-zA-Z0-9_-]+", task_id):
        raise SystemExit("Use the exact task ID returned by the submission.")
    return f"{TASKS}/{task_id}"


def result(task_id, wait):
    end = time.monotonic() + wait
    last = None
    while True:
        status = json.loads(action(task_path(task_id) + "#assignment_status"))
        if status.get("task") != task_id:
            raise SystemExit("The response did not identify this task.")
        if wait and status["state"] != last:
            last = status["state"]
            print(
                {
                    "offered": "Waiting for the assistant to start.",
                    "working": "Working on it.",
                    "in_review": "Ready for review. Use continue to ask for changes.",
                    "needs_answer": "The assistant has a question.",
                }.get(last, last),
                file=sys.stderr,
                flush=True,
            )
        if status["state"] not in {"offered", "working"} or time.monotonic() >= end:
            return status
        time.sleep(min(2.0, max(0.0, end - time.monotonic())))


def submit(command):
    [person] = json.loads(run("tilo-runtime", "--device-info"))["people"]
    worker = "scout" if command.verb == "submit" else "critic"
    who = {"agent": {"id": worker, "person": person}}
    key = str(command.key or uuid.uuid4())
    print(f"Retry key  {key}", file=sys.stderr, flush=True)
    if command.verb == "submit":
        excerpt = sys.stdin.buffer.read(4 * 32768 + 1).decode("utf-8")
        if not excerpt.strip() or len(excerpt) > 32768:
            raise SystemExit(
                "Provide 1 to 32768 characters of selected UTF-8 text on stdin."
            )
        version = command.revision or hashlib.sha256(excerpt.encode()).hexdigest()
        extra = {"goal": command.goal} if command.goal else {}
        item = action(
            TASKS + "#submit_assignment",
            who=who,
            submission=key,
            source=command.source,
            revision=version,
            anchor=command.anchor,
            snapshot=excerpt,
            independent=True,
            seconds=command.seconds,
            **extra,
        )
    else:
        item = action(
            task_path(command.task) + "#request_review",
            who=who,
            submission=key,
            question=command.question,
        )
    if item.get("app") != TASKS or item.get("kind") != "tl.so.tilo.tasks.Task":
        raise SystemExit("No task reference returned.")
    return item["id"]


def stop():
    state = ROOT / "state"
    if (state / "daemon.pid").exists():
        run("tilo-local", "daemon", "--stop", "--state", str(state))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    verbs = parser.add_subparsers(dest="verb", required=True)
    verbs.add_parser("start")
    verbs.add_parser("stop")
    recent = verbs.add_parser("recent")
    recent.add_argument("--results-only", action="store_true")
    drafts = verbs.add_parser("drafts", help="check or change automatic first drafts")
    drafts.add_argument(
        "--seconds", type=int, help="1 to 600 seconds per check, or 0 to turn off"
    )
    for verb in ("submit", "review", "status", "answer", "recover", "continue"):
        sub = verbs.add_parser(verb)
        sub.add_argument(
            "--wait", type=int, default=0, help="seconds to follow this task"
        )
        if verb != "submit":
            sub.add_argument("task")
        if verb in ("submit", "review"):
            sub.add_argument(
                "--key", type=uuid.UUID, help="reuse only to retry the same submission"
            )
        if verb == "submit":
            sub.add_argument("--goal")
            sub.add_argument("--source", default="selection")
            sub.add_argument("--revision")
            sub.add_argument("--anchor", default="")
            sub.add_argument(
                "--seconds", default=0, type=int, help="limit total working time"
            )
        elif verb == "review":
            sub.add_argument("question")
        elif verb in ("answer", "recover", "continue"):
            sub.add_argument("generation")
            sub.add_argument("run")
            if verb == "recover":
                sub.add_argument(
                    "--extra-seconds",
                    type=int,
                    default=0,
                    help="only after the time limit was reached",
                )
    args = parser.parse_args()
    if args.verb == "stop":
        stop()
        return
    model = start()
    if args.verb == "start":
        print(f"Local trial ready with {model}.")
        return
    if args.verb == "drafts":
        if args.seconds is None:
            choice = action("workspace/proposals#list")
        else:
            if not 0 <= args.seconds <= 600:
                sys.exit("Choose 1 to 600 seconds, or 0 to turn off automatic drafts.")
            if args.seconds:
                check_destination(model)
            choice = action(
                "workspace/proposals#set-context-suggestions",
                enabled=args.seconds > 0,
                draftSeconds=args.seconds,
            )
            if choice.get("draftSeconds") != args.seconds or choice.get(
                "contextSuggestions"
            ) != (args.seconds > 0):
                sys.exit("The host did not confirm the draft setting.")
        print(
            json.dumps(
                {name: choice[name] for name in ("contextSuggestions", "draftSeconds")}
            )
        )
        return
    if args.verb == "recent":
        refs = json.loads(
            action(TASKS + "#recent_assignments", results_only=args.results_only)
        )
        print(json.dumps(refs, ensure_ascii=False, indent=2))
        return
    if args.verb != "status":
        check_destination(model)
    if args.verb in ("submit", "review"):
        task_id = submit(args)
        print(f"Task  {task_id}", file=sys.stderr, flush=True)
    else:
        task_id = args.task
        if args.verb in ("answer", "recover", "continue"):
            verb, field, limit = {
                "answer": ("answer_assignment", "answer", 4096),
                "continue": ("continue_assignment", "instruction", 4096),
                "recover": ("recover_assignment", "cause", 2048),
            }[args.verb]
            words = sys.stdin.read(limit + 2)
            if (
                not words.strip()
                or len(words.rstrip("\n")) > limit
                or len(words) > limit + 1
            ):
                sys.exit(f"Provide 1 to {limit} characters on stdin.")
            extra = (
                {"extra_seconds": args.extra_seconds}
                if args.verb == "recover" and args.extra_seconds
                else {}
            )
            action(
                task_path(task_id) + "#" + verb,
                generation=args.generation,
                run=args.run,
                **{field: words.strip()},
                **extra,
            )
    print(json.dumps(result(task_id, args.wait), ensure_ascii=False, indent=2))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, subprocess.TimeoutExpired) as error:
        sys.exit(f"Local trial could not confirm the operation. {error}")
