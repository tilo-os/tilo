"""Main's kept builds: the newest commit a check passed at, its run, and that run's artifacts."""
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

# A fake `t`: the board's coverage, a run whose answer is kept, and its outputs. The first commit
# has no verdict for `c`, this checkout's own commit passed it (a kept head the helper can read).
FAKE_T = r"""#!/bin/bash
printf '%s\n' "$*" >> "$T_CALLS"
case $1 in
    main)
        at=$(git rev-parse HEAD 2>/dev/null) || at=$(printf 'a%.0s' {1..40})
        printf '{"repo":"tilo","warm":[],"commits":[{"sha":"%s","checks":{"c":null}},{"sha":"%s","checks":{"c":true}}]}\n' \
            "$at" "$at"
        ;;
    test)
        printf '%s\n' '{"run":"rkept"}'
        ;;
    outputs)
        to=
        prev=
        for a in "$@"; do
            [[ $prev == --to ]] && to=$a
            prev=$a
        done
        mkdir -p "$to/target/out"
        printf 'kept\n' > "$to/target/out/f"
        printf '%s\n' "$to/target/out/f"
        ;;
    *) exit 9 ;;
esac
"""


class KeptBuildsTests(unittest.TestCase):
    def run_helper(self, *args: str) -> subprocess.CompletedProcess:
        return subprocess.run(
            ["bash", "dist/dev/kept-builds.sh", *args],
            cwd=ROOT, env=self.environment, capture_output=True, text=True, check=False,
        )

    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        work = Path(self.directory.name)
        bin_dir = work / "bin"
        bin_dir.mkdir()
        (bin_dir / "t").write_text(FAKE_T)
        (bin_dir / "t").chmod(0o755)
        self.calls = work / "calls"
        self.environment = dict(os.environ)
        self.environment.update({
            "PATH": f"{bin_dir}:{self.environment['PATH']}",
            "HOME": str(work),
            "XDG_CACHE_HOME": str(work / "cache"),
            "T_CALLS": str(self.calls),
        })

    def tearDown(self):
        self.directory.cleanup()

    def checkout_commit(self) -> str:
        """This checkout's commit, or a fixed one where the tree has no git (a t job's copy)."""
        at = subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True, text=True)
        return at.stdout.strip() if at.returncode == 0 else "a" * 40

    def test_the_newest_commit_a_check_passed_at_names_the_run_its_artifacts_come_from(self):
        at = self.checkout_commit()
        head = self.run_helper("head", "c")
        self.assertEqual(head.returncode, 0, head.stderr)
        self.assertEqual(head.stdout.strip(), at)

        kept = self.run_helper("kept", "c")
        self.assertEqual(kept.returncode, 0, kept.stderr)
        self.assertEqual(kept.stdout.strip(), f"{at} rkept")

        out = Path(self.directory.name) / "out"
        fetched = self.run_helper("fetch", "c", str(out))
        self.assertEqual(fetched.returncode, 0, fetched.stderr)
        self.assertEqual((out / "target/out/f").read_text(), "kept\n")

        # The coverage is asked once for this repo, not again for each of its checks.
        asked = self.calls.read_text().splitlines()
        self.assertEqual([line for line in asked if line.startswith("main ")].__len__(), 1, asked)
        # A run of the kept answer, never a build of this checkout's state: one for `kept`, one
        # for the `fetch` that asks it again.
        self.assertEqual([line for line in asked if line.startswith("test ")],
                         [f"test --rev {at} c --detach --json"] * 2, asked)

    def test_a_check_no_recent_commit_of_main_passed_at_has_no_kept_build(self):
        self.assertEqual(self.run_helper("head", "never").returncode, 1)
        self.assertEqual(self.run_helper("kept", "never").returncode, 1)
        self.assertEqual(self.run_helper("fetch", "never", self.directory.name + "/none").returncode, 1)
