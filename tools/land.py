#!/usr/bin/env python3
"""Land the commits checked out here on main: rebase onto main, push, and again while main moves.

    tools/land.py                  rebase HEAD onto origin's main and push it there
    tools/land.py --attempts 20    allow more rounds while main keeps moving
    tools/land.py --max-net 140    refuse to push when the change adds more than 140 lines net

Everyone pushes straight to main, and the push hook lints what a push changes before its refs
leave (tools/ci/pre_push_lint.py). When main moves while the lint runs, the remote refuses the
push for its old value, whatever the lint said. Each round here fetches main, rebases onto it and
pushes again at once. The hook remembers a pass by the push's own patch, so a rebase that leaves
the pushed change as it was is sent on that pass in seconds, even when main edited the same files
elsewhere; one whose conflict resolution changed the patch is linted again, and t answers each
check whose reads main left alone from its cache.

A round ends the landing when the push lands, when the hook refuses the change itself (its lint
failed: fix it and land again), when the rebase meets a conflict (the rebase is aborted, and the
branch is left as it was), or when the push fails for anything but main having moved. An edit to
a tracked file that is not committed is refused first, as the rebase would refuse it; untracked
files stay where they are, and the hook lints the pushed commit's files without them.

With --max-net, every round measures the change against main after its rebase (lines added
less lines removed) and refuses to push past the limit: a rebase that regenerates files can grow
a change after its author last counted it.
"""
from __future__ import annotations

import argparse
from pathlib import Path
import subprocess
import sys
import time

MAIN = "main"
# What the push hook writes when it refuses the change itself: another round would refuse it
# again, after linting it again.
REFUSED = "pre-push: refusing"


def say(message: str) -> None:
    print(f"land: {message}", file=sys.stderr, flush=True)


def git(root: Path, *args: str, check: bool = True) -> subprocess.CompletedProcess:
    return subprocess.run(["git", "-C", str(root), *args], capture_output=True, text=True,
                          check=check)


def fetch_main(root: Path, remote: str) -> str:
    git(root, "fetch", "--quiet", remote, MAIN)
    return git(root, "rev-parse", "FETCH_HEAD").stdout.strip()


def contains(root: Path, commit: str) -> bool:
    return git(root, "merge-base", "--is-ancestor", commit, "HEAD", check=False).returncode == 0


def rebase(root: Path, main: str) -> bool:
    """Rebase HEAD onto main; on a conflict, abort it and leave the branch as it was."""
    result = git(root, "rebase", "--quiet", main, check=False)
    if result.returncode == 0:
        return True
    for line in (result.stdout + result.stderr).strip().splitlines():
        say(line)
    git(root, "rebase", "--abort", check=False)
    return False


def net_lines(root: Path, main: str) -> int:
    """Lines the change adds less the lines it removes, against main."""
    net = 0
    for line in git(root, "diff", "--numstat", f"{main}...HEAD").stdout.splitlines():
        added, removed, _ = line.split("\t", 2)
        if added != "-":
            net += int(added) - int(removed)
    return net


def push(root: Path, remote: str) -> tuple[int, str]:
    """Push HEAD to main, showing what Git and the hook say as they say it."""
    process = subprocess.Popen(["git", "-C", str(root), "push", remote, f"HEAD:{MAIN}"],
                               stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    said = []
    assert process.stdout is not None
    for line in process.stdout:
        sys.stderr.write(line)
        sys.stderr.flush()
        said.append(line)
    return process.wait(), "".join(said)


def land(root: Path, remote: str, attempts: int, max_net: int | None = None) -> int:
    if git(root, "status", "--porcelain", "--untracked-files=no").stdout.strip():
        say("tracked files here have changes that are not committed; commit or drop them "
            "first: the rebase needs them clean")
        return 1
    started = time.monotonic()
    for attempt in range(1, attempts + 1):
        main = fetch_main(root, remote)
        if not contains(root, main):
            say(f"rebasing onto main at {main[:12]}")
            if not rebase(root, main):
                say("the rebase met a conflict and was aborted; resolve it with "
                    f"`git rebase {remote}/{MAIN}` and land again")
                return 1
        if git(root, "rev-parse", "HEAD").stdout.strip() == main:
            say("main already holds everything checked out here; nothing to land")
            return 0
        if max_net is not None and (net := net_lines(root, main)) > max_net:
            say(f"the change adds {net} lines net against main, past --max-net {max_net}; "
                "not pushing")
            return 1
        status, output = push(root, remote)
        if status == 0:
            head = git(root, "rev-parse", "HEAD").stdout.strip()
            say(f"landed {head[:12]} on main in {time.monotonic() - started:.0f}s "
                f"(attempt {attempt})")
            return 0
        if REFUSED in output:
            say("the push hook refused the change (above); fix it and land again")
            return status
        if contains(root, fetch_main(root, remote)):
            say("the push failed (above), and not because main moved; not retrying")
            return status
        say(f"main moved while the push ran (attempt {attempt} of {attempts}); "
            "rebasing and pushing again")
    say(f"main moved under each of {attempts} attempts; run tools/land.py again")
    return 1


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--remote", default="origin", help="the remote whose main to land on")
    parser.add_argument("--attempts", type=int, default=10,
                        help="how many rounds of rebase and push to make while main moves")
    parser.add_argument("--max-net", type=int,
                        help="refuse to push when the change adds more lines net than this")
    options = parser.parse_args(argv)
    if options.attempts < 1:
        parser.error("--attempts takes a positive number")
    root = Path(git(Path.cwd(), "rev-parse", "--show-toplevel").stdout.strip())
    return land(root, options.remote, options.attempts, options.max_net)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
