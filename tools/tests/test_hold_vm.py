"""A held VM step registers its box through t's attach agent, or says why it can't.

`tools/ci/hold-vm.sh` runs in a check's micro-VM, puts a shell on a socket and hands it to the
agent as the VM's `console`, so `t vm list` shows the box and `t vm console` reaches it. A server
that gives the job no attach token, or a guest without the tools, must leave the check running
and say the box is not reachable.
"""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
HELPER = ROOT / "tools/ci/hold-vm.sh"
BASH = shutil.which("bash")


class HoldVmTests(unittest.TestCase):
    def run_helper(self, env, *args):
        base = {"PATH": os.environ["PATH"], "HOME": os.environ.get("HOME", "/tmp")}
        base.update(env)
        return subprocess.run([BASH, str(HELPER), *args], capture_output=True, text=True, env=base, timeout=60)

    def test_without_an_attach_token_the_check_goes_on_and_says_so(self):
        result = self.run_helper({"T_ATTACH_URL": "", "T_ATTACH_TOKEN": ""}, "a box", "600")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("gives jobs no attach token", result.stderr)

    def test_without_its_tools_the_check_goes_on_and_says_so(self):
        with tempfile.TemporaryDirectory() as empty:
            result = self.run_helper(
                {"T_ATTACH_URL": "https://t.example", "T_ATTACH_TOKEN": "tok", "PATH": empty}, "a box", "600"
            )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("no python3", result.stderr)

    def test_it_fetches_the_agent_and_registers_a_shell_as_the_console(self):
        with tempfile.TemporaryDirectory() as d:
            d = Path(d)
            tools, calls = d / "bin", d / "calls"
            tools.mkdir()
            # Each tool records what the helper gave it: the relay socat would have served, the
            # agent curl would have fetched, and the agent itself.
            for name, body in {
                "curl": (
                    f'printf "curl %s\\n" "$*" >> {calls}\n'
                    'while [ $# -gt 0 ]; do case $1 in -o) out=$2; shift 2 ;; *) shift ;; esac; done\n'
                    ': > "$out"\n'
                ),
                # The shell server stays while the helper does; the agent call returns at once.
                "python3": (
                    f'printf "python3 %s\\n" "$*" >> {calls}\n'
                    'case "$*" in *vm-shell.py*) exec sleep 60 ;; esac\n'
                ),
            }.items():
                tool = tools / name
                tool.write_text("#!/bin/sh\n" + body)
                tool.chmod(0o755)
            result = self.run_helper(
                {
                    "T_ATTACH_URL": "https://t.example/",
                    "T_ATTACH_TOKEN": "tok",
                    "T_ATTACH_JOB": "j7-3",
                    "PATH": f"{tools}:/usr/bin:/bin",
                },
                "a box, held",
                "600",
            )
            calls = calls.read_text().splitlines()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("t vm console j7-3", result.stderr)
        agent = next(c for c in calls if c.startswith("curl "))
        self.assertIn("https://t.example/v1/attach-agent/agent.py", agent)
        self.assertIn("Bearer tok", agent)
        run = next(c for c in calls if c.startswith("python3 ") and "--label" in c)
        self.assertIn("--label a box, held --lifetime 600 --max 4200 --console unix:", run)
        self.assertTrue(run.endswith(" -- sleep 600"), run)
        shell = next(c for c in calls if "vm-shell.py" in c)
        self.assertIn("vm-shell.py unix:", shell)
        self.assertIn("--console unix:", run)


if __name__ == "__main__":
    unittest.main()
