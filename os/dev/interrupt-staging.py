"""Interrupt a live staging write in the disposable Fedora guest."""
import json
import os
import signal
import subprocess
import time
from pathlib import Path

directory = Path.cwd()
progress = directory / "04-progress-killed.jsonl"
with subprocess.Popen([directory / "imager", "--tilo-staging-helper",
                       directory / "04-request.json", progress], start_new_session=True) as helper:
    deadline = time.monotonic() + 900
    try:
        while not progress.exists() and helper.poll() is None and time.monotonic() < deadline:
            time.sleep(0.05)
        with progress.open() as stream:
            while helper.poll() is None and time.monotonic() < deadline:
                offset = stream.tell()
                line = stream.readline()
                if not line.endswith("\n"):
                    stream.seek(offset)
                    time.sleep(0.05)
                    continue
                item = json.loads(line)
                if item.get("step") == "write-root" and 0 < item["done_bytes"] < item["total_bytes"]:
                    os.killpg(helper.pid, signal.SIGKILL)
                    if helper.wait() != -signal.SIGKILL:
                        raise SystemExit("the staging helper exited before the interruption")
                    break
            else:
                raise SystemExit(f"no partial write-root before timeout or helper exit ({helper.poll()})")
    finally:
        if helper.poll() is None:
            os.killpg(helper.pid, signal.SIGKILL)
