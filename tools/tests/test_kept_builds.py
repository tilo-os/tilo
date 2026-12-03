"""Main's kept builds: the newest commit a check passed at, and its run's artifacts, for a tree
whose inputs for the check are that commit's."""
import json
import os
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]

# A fake `t`: the board's coverage (T_FAKE_SHA passed `c`, nothing else has a verdict), a run whose
# answer is kept, and its outputs.
FAKE_T = r"""#!/bin/bash
printf '%s\n' "$*" >> "$T_CALLS"
case $1 in
    main)
        if [ -n "${T_FAKE_COVERAGE:-}" ]; then
            cat "$T_FAKE_COVERAGE"
        else
            printf '{"repo":"tilo","warm":[],"commits":[{"sha":"%s","checks":{"session-tilolang":true,"prog":true}}]}\n' "$T_FAKE_SHA"
        fi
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
    def run_helper(self, *args: str, env: dict | None = None) -> subprocess.CompletedProcess:
        return subprocess.run(
            ["bash", "dist/dev/kept-builds.sh", *args],
            cwd=ROOT, env=(env or self.environment), capture_output=True, text=True, check=False,
        )

    def git(self, *args: str) -> str:
        done = subprocess.run(
            ["git", "-C", str(self.tree), "-c", "user.name=test", "-c", "user.email=test@example.com",
             *args],
            capture_output=True, text=True, check=True,
        )
        return done.stdout.strip()

    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        work = Path(self.directory.name)
        bin_dir = work / "bin"
        bin_dir.mkdir()
        (bin_dir / "t").write_text(FAKE_T)
        (bin_dir / "t").chmod(0o755)
        self.calls = work / "calls"
        # The tree a kept build is judged against: two commits, the compiler's crate changed in
        # the second. A `t` job's copy of a checkout has no git, so the test brings its own.
        self.tree = work / "tree"
        self.tree.mkdir()
        self.git("init", "-q")
        (self.tree / "crates/lang/tilolang").mkdir(parents=True)
        (self.tree / "crates/lang/tilolang/x.rs").write_text("zero\n")
        (self.tree / "crates/ui").mkdir(parents=True)
        (self.tree / "crates/ui/y.rs").write_text("ui\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "an older compiler")
        self.older = self.git("rev-parse", "HEAD")
        (self.tree / "crates/lang/tilolang/x.rs").write_text("one\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "the kept head")
        self.kept = self.git("rev-parse", "HEAD")
        (self.tree / "crates/lang/tilolang/x.rs").write_text("two\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "another compiler")
        self.changed = self.git("rev-parse", "HEAD")
        self.git("checkout", "-q", self.kept)
        self.environment = dict(os.environ)
        self.environment.update({
            "PATH": f"{bin_dir}:{self.environment['PATH']}",
            "HOME": str(work),
            "XDG_CACHE_HOME": str(work / "cache"),
            "T_CALLS": str(self.calls),
            "T_FAKE_SHA": self.kept,
            "TILO_KEPT_TREE": str(self.tree),
        })

    def tearDown(self):
        self.directory.cleanup()

    def test_the_newest_commit_a_check_passed_at_names_the_run_its_artifacts_come_from(self):
        head = self.run_helper("head", "session-tilolang")
        self.assertEqual(head.returncode, 0, head.stderr)
        self.assertEqual(head.stdout.strip(), self.kept)

        kept = self.run_helper("kept", "session-tilolang")
        self.assertEqual(kept.returncode, 0, kept.stderr)
        self.assertEqual(kept.stdout.strip(), f"{self.kept} rkept")

        out = Path(self.directory.name) / "out"
        fetched = self.run_helper("fetch", "session-tilolang", str(out))
        self.assertEqual(fetched.returncode, 0, fetched.stderr)
        self.assertEqual((out / "target/out/f").read_text(), "kept\n")

        # The coverage is asked once for this repo, not again for each of its checks.
        asked = self.calls.read_text().splitlines()
        self.assertEqual([line for line in asked if line.startswith("main ")], ["main --repo tilo --coverage=200 --json"], asked)
        # A run of the kept answer, never a build of this checkout's state: one for `kept`, one
        # for the `fetch` that asks it again.
        self.assertEqual([line for line in asked if line.startswith("test ")],
                         [f"test --rev {self.kept} session-tilolang --detach --json"] * 2, asked)

    def test_a_tree_on_an_older_head_takes_that_head_s_kept_build(self):
        coverage = Path(self.directory.name) / "coverage.json"
        coverage.write_text(json.dumps({"commits": [
            {"sha": self.kept, "checks": {"session-tilolang": True}},
            {"sha": self.older, "checks": {"session-tilolang": True}},
        ]}))
        env = dict(self.environment, T_FAKE_COVERAGE=str(coverage))
        # The newest head main passed at has the other compiler; this tree is the older head's.
        self.git("checkout", "-q", self.older)
        kept = self.run_helper("kept", "session-tilolang", env=env)
        self.assertEqual(kept.returncode, 0, kept.stderr)
        self.assertEqual(kept.stdout.strip(), f"{self.older} rkept")
        # The newest head it passed at is still what `head` means.
        self.assertEqual(self.run_helper("head", "session-tilolang", env=env).stdout.strip(), self.kept)

    def test_a_compiler_differing_only_in_its_tests_is_the_kept_build(self):
        self.git("checkout", "-q", self.kept)
        tests = self.tree / "crates/lang/tilolang/tests"
        tests.mkdir()
        (tests / "t.rs").write_text("a test\n")
        self.git("add", "-A")
        # `cargo build --bin` compiles no test, so the kept run's compiler is this tree's.
        kept = self.run_helper("kept", "--index", "session-tilolang")
        self.assertEqual(kept.returncode, 0, kept.stderr)
        self.assertEqual(kept.stdout.strip(), f"{self.kept} rkept")
        self.assertEqual(self.run_helper("kept", "session-tilolang").returncode, 0)

    def test_a_staged_session_interface_invalidates_the_compiler(self):
        self.git("checkout", "-q", self.kept)
        surface = self.tree / "apps/tl/session/surface.json"
        surface.parent.mkdir(parents=True, exist_ok=True)
        surface.write_text("{}\n")
        self.git("add", "apps/tl/session/surface.json")
        self.assertEqual(self.run_helper("kept", "--index", "session-tilolang").returncode, 1)

    def test_a_tree_that_changes_the_pieces_inputs_gets_its_own_build(self):
        self.git("checkout", "-q", self.changed)
        self.assertEqual(self.run_helper("kept", "session-tilolang").returncode, 1)
        self.assertEqual(self.run_helper("fetch", "session-tilolang", self.directory.name + "/none").returncode, 1)
        # The working tree is judged; a commit stages that too: the hook's `--index` sees what
        # this commit would carry.
        self.git("checkout", "-q", self.kept)
        # The commit's index carries another compiler while the working tree is the kept
        # commit's: the hook's comparison is the staged one, and the working tree's still passes.
        blob = subprocess.run(["git", "-C", str(self.tree), "hash-object", "-w", "--stdin"],
                              input="staged\n", capture_output=True, text=True, check=True).stdout.strip()
        self.git("update-index", "--cacheinfo", f"100644,{blob},crates/lang/tilolang/x.rs")
        self.assertEqual(self.run_helper("kept", "--index", "session-tilolang").returncode, 1)
        self.assertEqual(self.run_helper("kept", "session-tilolang").returncode, 0)

    def test_a_compiler_that_embeds_a_file_outside_its_crates_is_that_files(self):
        self.git("checkout", "-q", self.kept)
        compiler = self.tree / "crates/lang/tilolang/x.rs"
        compiler.write_text(
            'const PARTS: &str = include_str!("../../../apps/tl/shell/parts.tl");\n')
        shell = self.tree / "apps/tl/shell"
        shell.mkdir(parents=True)
        (shell / "parts.tl").write_text("the shell's card\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "a compiler embedding the shell")
        embedding = self.git("rev-parse", "HEAD")
        env = dict(self.environment, T_FAKE_SHA=embedding)
        # A file the compiler does not embed is no input of it: this tree is the kept head's.
        (self.tree / "crates/ui/y.rs").write_text("ui changed\n")
        held = self.run_helper("kept", "session-tilolang", env=env)
        self.assertEqual(held.returncode, 0, held.stderr)
        self.assertEqual(held.stdout.strip(), f"{embedding} rkept")
        # The file its code embeds is: a change to it builds this tree's own compiler.
        (shell / "parts.tl").write_text("the shell's card, changed\n")
        self.assertEqual(self.run_helper("kept", "session-tilolang", env=env).returncode, 1)

    def test_taking_no_kept_build_is_a_wait_of_zero(self):
        env = dict(self.environment, TILO_KEPT_WAIT="0")
        self.assertEqual(self.run_helper("kept", "c", env=env).returncode, 1)

    def test_a_check_no_recent_commit_of_main_passed_at_has_no_kept_build(self):
        self.assertEqual(self.run_helper("head", "never").returncode, 1)
        self.assertEqual(self.run_helper("kept", "never").returncode, 1)
        self.assertEqual(self.run_helper("fetch", "never", self.directory.name + "/none").returncode, 1)

    def test_a_cargo_checks_inputs_are_the_packages_its_build_links(self):
        # A workspace where `prog` builds `a`, which links `b`; `c` is no part of it.
        tree = Path(self.directory.name) / "cargo-tree"
        for name in ("a", "b", "c"):
            (tree / name / "src").mkdir(parents=True)
            (tree / name / "src/lib.rs").write_text("pub fn f() {}\n")
            (tree / name / "Cargo.toml").write_text(
                f'[package]\nname = "{name}"\nversion = "0.1.0"\nedition = "2021"\n'
            )
        (tree / "a/Cargo.toml").write_text(
            '[package]\nname = "a"\nversion = "0.1.0"\nedition = "2021"\n'
            '\n[dependencies]\nb = { path = "../b" }\n'
        )
        (tree / "Cargo.toml").write_text('[workspace]\nmembers = ["a", "b", "c"]\nresolver = "2"\n')
        (tree / "t.toml").write_text('[[check]]\nname = "prog"\ncargo = "build -p a"\nrun = "true"\n')
        git = lambda *args: subprocess.run(
            ["git", "-C", str(tree), "-c", "user.name=test", "-c", "user.email=test@example.com", *args],
            capture_output=True, text=True, check=True,
        ).stdout.strip()
        git("init", "-q")
        # A checkout carries its lockfile, which the graph is read from (`--frozen`): one missing
        # is another tree's state, and no kept build is taken for it.
        (tree / "Cargo.lock").write_text(
            'version = 4\n\n[[package]]\nname = "a"\nversion = "0.1.0"\ndependencies = [\n "b",\n]\n'
            '\n[[package]]\nname = "b"\nversion = "0.1.0"\n\n[[package]]\nname = "c"\nversion = "0.1.0"\n'
        )
        git("add", "-A")
        git("commit", "-q", "-m", "the kept head")
        kept = git("rev-parse", "HEAD")
        env = dict(
            self.environment,
            TILO_KEPT_TREE=str(tree),
            XDG_CACHE_HOME=str(tree / "cache"),
            T_FAKE_SHA=kept,
        )
        # A change to a package the build does not link leaves its inputs the kept commit's.
        (tree / "c/src/lib.rs").write_text("pub fn f() { changed() }\n")
        self.assertEqual(self.run_helper("kept", "prog", env=env).returncode, 0)
        self.assertEqual(self.run_helper("kept", "prog", env=env).stdout.strip(), f"{kept} rkept")
        # A change to a package it links is its inputs' own, and it builds.
        (tree / "b/src/lib.rs").write_text("pub fn f() { changed() }\n")
        self.assertEqual(self.run_helper("kept", "prog", env=env).returncode, 1)
