import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from hang import HANG_BOUND

ROOT = Path(__file__).resolve().parents[2]

IDS_HEADER = "# tilolang ids: generated, commit it. Edit only through `tilolang ids --rename`.\n"


def lock_ids(path):
    """The live entries of a tilolang ids lock, name to id."""
    ids = {}
    for line in path.read_text().splitlines():
        if line.strip() and not line.lstrip().startswith("#"):
            name, _, id = line.partition("=")
            ids[name.strip()] = id.strip()
    return ids


class CommitHookTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name) / "repo"
        self.root.mkdir()
        self.git("init", "-q", "-b", "main")
        for key, value in (("user.name", "Test"), ("user.email", "test@example.org"), ("commit.gpgsign", "false")):
            self.git("config", key, value)
        paths = ["tools/policy/check_source_content.py", "tools/policy/check_public_references.py", "tools/policy/check_commit_message.py", "tools/policy/check_commit_policy.py", "tools/policy/check_wire_enums.py", "tools/policy/check_format_migrations.py", "tools/policy/check_socket_paths.py", "tools/policy/check_catalogue_coverage.py", "tools/policy/check_copy_language.py", "tools/policy/crate_paths.py", "tools/policy/judged.py", "tools/policy/added_line_policy.py", "tools/policy/rust_source.py", "tools/ci/comparison_range.py", "tools/dev/install-git-hooks.py", ".githooks/pre-merge-commit", ".githooks/commit-msg", ".githooks/python.sh", ".githooks/merge-generated", ".githooks/merge-generated.py"]
        for name in paths:
            dest = self.root / name
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / name, dest)
        # Exercise the production content checker through Git; the unrelated
        # Rust/workspace checks in the full hook have their own contract tests.
        pre = self.root / ".githooks/pre-commit"
        pre.write_text('#!/bin/sh\nexec python3 "$(git rev-parse --show-toplevel)/tools/policy/check_source_content.py" --staged\n')
        pre.chmod(0o755)
        self.manifest([])
        self.git("add", "--", ".")
        self.git("commit", "--no-verify", "-qm", "test: establish text fixture")
        self.base = self.git("rev-parse", "HEAD").stdout.strip()
        self.run_installer()

    def git(self, *args, check=True):
        return subprocess.run(["git", "-C", str(self.root), *args], capture_output=True, text=True, check=check)

    def run_installer(self, check=True, root=None):
        root = root or self.root
        return subprocess.run(["python3", str(root / "tools/dev/install-git-hooks.py")], cwd=root, capture_output=True, text=True, check=check)

    def manifest(self, entries):
        path = self.root / "tools/policy/source_content_exceptions.json"
        path.write_text(json.dumps(entries) + "\n")
        self.git("add", "--", str(path.relative_to(self.root)))

    def stage(self, name, data):
        (self.root / name).write_bytes(data)
        self.git("add", "--", name)

    def ci(self, head_ref=None):
        env = dict(os.environ)
        if head_ref is not None:
            env["PR_HEAD_REF"] = head_ref
        return subprocess.run(["python3", str(self.root / "tools/policy/check_commit_policy.py"), "", self.base], cwd=self.root, capture_output=True, text=True, env=env)

    def test_subject_scope_breaking_marker_and_multiline_body(self):
        self.stage("source", b"text\n")
        self.git("commit", "-qm", "feat(shell)!: expose actions\n\nSeveral paragraphs are valid.\n\nBREAKING CHANGE: callers now use resources.")
        self.assertEqual(self.ci().returncode, 0)

    def test_malformed_message_is_rejected_with_actionable_examples(self):
        self.stage("source", b"text\n")
        before = self.git("rev-parse", "HEAD").stdout
        result = self.git("commit", "-qm", "update stuff", check=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("fix(shell): preserve window identity", result.stderr)
        self.assertEqual(self.git("rev-parse", "HEAD").stdout, before)

    def test_pull_request_head_branch_with_a_tracker_id_is_rejected(self):
        self.stage("source", b"text\n")
        self.git("commit", "-qm", "fix(ui): handle focus")
        # Spelled in pieces so this file does not trip the check it tests.
        bad = "bob/ti" + "l-" + "42-focus"
        result = self.ci(head_ref=bad)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("branch name", result.stderr)
        self.assertEqual(self.ci(head_ref="fix/focus-handling").returncode, 0)

    def test_unknown_type_empty_scope_and_missing_body_separator_fail(self):
        self.stage("source", b"text\n")
        for message in ("unknown(ui): change", "fix(): change", "fix( ): change", "fix(ui): change\nBody without a separator", "fix(ui):"):
            with self.subTest(message=message):
                self.assertNotEqual(self.git("commit", "-qm", message, check=False).returncode, 0)

    def test_staged_content_wins_over_worktree_and_handles_spaces(self):
        self.stage("name with spaces.txt", b"bad\r\n")
        (self.root / "name with spaces.txt").write_bytes(b"fixed\n")
        result = self.git("commit", "-qm", "fix: correct line endings", check=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("name with spaces.txt: non-LF", result.stderr)
        self.stage("name with spaces.txt", b"fixed\n")
        (self.root / "name with spaces.txt").write_bytes(b"\0dirty worktree")
        self.git("commit", "-qm", "fix: stage correct bytes")
        self.assertEqual(self.git("show", "HEAD:name with spaces.txt").stdout, "fixed\n")

    def test_nul_invalid_utf8_and_bare_cr_do_not_depend_on_extension(self):
        for data in (b"\0binary", b"\xff", b"line\rend"):
            with self.subTest(data=data):
                self.stage("source.rs", data)
                result = self.git("commit", "-qm", "test: exercise content", check=False)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("new/modified non-text or non-LF blobs are forbidden", result.stderr)

    def test_added_exception_cannot_admit_new_binary(self):
        self.stage("new.bin", b"\0binary")
        oid = self.git("rev-parse", ":new.bin").stdout.strip()
        self.manifest([{"path": "new.bin", "oid": oid, "reason": "Not a permission to add binary"}])
        self.assertNotEqual(self.git("commit", "-qm", "test: add exception", check=False).returncode, 0)
        self.git("commit", "--no-verify", "-qm", "test: bypass hook")
        result = self.ci()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("new.bin: non-text", result.stderr)

    def test_unchanged_legacy_binary_allowed_modified_binary_rejected_and_deletion_allowed(self):
        self.stage("legacy.bin", b"\0original")
        oid = self.git("rev-parse", ":legacy.bin").stdout.strip()
        self.manifest([{"path": "legacy.bin", "oid": oid, "reason": "Established legacy fixture"}])
        self.git("commit", "--no-verify", "-qm", "test: establish legacy baseline")
        self.base = self.git("rev-parse", "HEAD").stdout.strip()
        self.stage("source", b"text\n")
        self.git("commit", "-qm", "docs: retain unchanged legacy asset")
        self.stage("legacy.bin", b"\0replacement")
        oid = self.git("rev-parse", ":legacy.bin").stdout.strip()
        self.manifest([{"path": "legacy.bin", "oid": oid, "reason": "Changed pin does not authorize bytes"}])
        self.assertNotEqual(self.git("commit", "-qm", "test: replace asset", check=False).returncode, 0)
        self.git("rm", "-f", "--", "legacy.bin")
        self.git("commit", "-qm", "chore: remove legacy asset")
        self.assertEqual(self.ci().returncode, 0)

    def test_ci_catches_bypassed_message_and_intermediate_binary_additions(self):
        self.stage("source", b"text\n")
        self.git("commit", "--no-verify", "-qm", "not conventional")
        self.stage("added.bin", b"\0payload")
        self.git("commit", "--no-verify", "-qm", "test: add payload")
        self.git("rm", "--", "added.bin")
        self.git("commit", "--no-verify", "-qm", "test: remove payload")
        result = self.ci()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Use type(optional-scope)", result.stderr)
        self.assertIn("added.bin: non-text", result.stderr)

    def test_ci_batch_reader_checks_large_and_intermediate_blobs(self):
        # Exceed pipe capacity, mix empty and repeated blobs, and restore/remove
        # forbidden bytes later. Checking only the final tree must still fail.
        for index in range(64):
            self.stage(f"text {index}.txt", ("UTF-8 text λ\n" * 8192).encode())
        self.stage("empty.txt", b"")
        self.stage("intermediate.bin", b"forbidden\0bytes\n")
        self.stage("restored.txt", b"forbidden\r\n")
        self.git("commit", "--no-verify", "-qm", "test: establish large intermediate changes")
        self.git("rm", "--", "intermediate.bin")
        self.stage("restored.txt", b"valid final text\n")
        self.git("commit", "-qm", "fix: restore final text")
        result = self.ci()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("intermediate.bin: non-text", result.stderr)
        self.assertIn("restored.txt: non-LF", result.stderr)

    def test_ci_batch_reader_rejects_missing_and_non_blob_objects(self):
        for oid in ("a" * 40, self.base):
            with self.subTest(oid=oid):
                result = subprocess.run(
                    ["python3", "-c",
                     "from pathlib import Path; import sys; from check_commit_policy import blob_reader\n"
                     "with blob_reader(Path(sys.argv[1])) as read: read(sys.argv[2].encode())",
                     str(self.root), oid],
                    cwd=ROOT / "tools/policy", capture_output=True, text=True, timeout=HANG_BOUND)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("Cannot inspect exact changed blob", result.stderr)

    def test_genuine_generated_merge_revert_fixup_and_codegen_messages(self):
        self.stage("source", b"first\n")
        self.git("commit", "-qm", "fix(shell): correct source")
        target = self.git("rev-parse", "HEAD").stdout.strip()
        self.git("revert", "--no-edit", target)
        self.git("switch", "-qc", "feature")
        self.stage("feature", b"feature\n")
        self.git("commit", "-qm", "feat(ui): add feature")
        self.git("switch", "-q", "main")
        self.stage("main", b"main\n")
        self.git("commit", "-qm", "chore(codegen): refresh bindings")
        self.git("merge", "--no-ff", "feature", "-m", "Merge branch 'feature'")
        self.stage("main", b"changed\n")
        self.git("commit", "-qm", "fix(ui): correct bindings")
        self.stage("main", b"again\n")
        self.git("commit", "--fixup=HEAD", "-q")
        self.assertEqual(self.ci().returncode, 0)

    def test_internal_tracker_references_are_rejected_in_authored_messages(self):
        # Built from parts so this file passes the check it exercises.
        key, link = "TIL" + "-512", "https://linear" + ".app/tilo/issue/x"
        self.stage("source", b"text\n")
        for message in ("fix(shell): keep focus (" + key + ")", "fix(shell): keep focus\n\nSee " + link + "."):
            with self.subTest(message=message):
                result = self.git("commit", "-qm", message, check=False)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("internal issue tracker", result.stderr)
        self.git("commit", "--no-verify", "-qm", "fix(shell): keep focus (" + key + ")")
        result = self.ci()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("internal issue tracker", result.stderr)

    def test_generated_merge_subjects_keep_historical_references(self):
        branch = "bob/" + "til" + "-136-focus"
        self.git("switch", "-qc", branch)
        self.stage("feature", b"feature\n")
        self.git("commit", "-qm", "feat(ui): add feature")
        self.git("switch", "-q", "main")
        self.git("merge", "--no-ff", branch, "-m", "Merge branch '" + branch + "'")
        self.assertEqual(self.ci().returncode, 0)

    def test_pull_request_title_check(self):
        script = str(self.root / "tools/policy/check_commit_message.py")
        title = lambda text: subprocess.run(["python3", script, "--title", text], capture_output=True, text=True)
        self.assertEqual(title("WIP: fix(shell): keep focus while typing").returncode, 0)
        result = title("fix(shell): keep focus (" + "TIL" + "-512)")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("internal issue tracker", result.stderr)

    def test_unobservable_new_history_fails_instead_of_passing(self):
        self.stage("source", b"text\n")
        self.git("commit", "-qm", "fix: create valid change")
        self.stage("source", b"next\n")
        self.git("commit", "-qm", "fix: create another change")
        head = self.git("rev-parse", "HEAD").stdout.strip()
        # Preserve the objects but mark the new commit shallow: a mere
        # object-existence check would otherwise incorrectly pass this case.
        (self.root / ".git/shallow").write_text(head + "\n")
        result = self.ci()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Incomplete new history", result.stderr)

    def test_ci_rejects_bypassed_credential_conflict_marker_and_dbg(self):
        # Each rule on its own --no-verify commit, removed again later: CI
        # inspects every new commit, not only the final tree.
        seeded = {
            "keys.env": (b"AWS=AKIA" + b"QZ7RXW2MPLK4TNVB\n", "keys.env:1: possible AWS access key"),
            "notes.md": (b"text\n" + b"<" * 7 + b" HEAD\n", "notes.md:2: merge-conflict marker"),
            "src/lib.rs": (b"fn f() {\n    dbg" + b"!(1);\n}\n", "src/lib.rs:2: dbg!"),
        }
        for name, (data, expected) in seeded.items():
            with self.subTest(name=name):
                self.base = self.git("rev-parse", "HEAD").stdout.strip()
                (self.root / name).parent.mkdir(parents=True, exist_ok=True)
                self.stage(name, data)
                self.git("commit", "--no-verify", "-qm", "test: seed " + name)
                self.git("rm", "-q", "--", name)
                self.git("commit", "--no-verify", "-qm", "test: remove " + name)
                result = self.ci()
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(expected, result.stderr)
                self.assertIn("only exception", result.stderr)
                self.assertNotIn("QZ7RXW2MPLK4TNVB", result.stderr)

    def test_ci_charges_only_added_lines_and_honours_the_allow_word(self):
        os.makedirs(self.root / "src")
        self.stage("src/lib.rs", b"fn f() {\n    dbg" + b"!(1);\n}\n")
        self.git("commit", "--no-verify", "-qm", "test: legacy dbg before the base")
        self.base = self.git("rev-parse", "HEAD").stdout.strip()
        self.stage("src/lib.rs", b"fn f() {\n    dbg" + b"!(1);\n}\nfn g() {}\n")
        self.stage("fixture.env", b"AWS=AKIA" + b"QZ7RXW2MPLK4TNVB # example key\n")
        os.makedirs(self.root / "vendor/up")
        self.stage("vendor/up/lib.rs", b"fn f() { dbg" + b"!(1); }\n")
        self.git("commit", "-qm", "test: touch a file with an existing dbg")
        result = self.ci()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_ci_charges_a_merge_only_with_its_resolution(self):
        dbg = b"    dbg" + b"!(1);\n"
        self.git("switch", "-qc", "side")
        self.stage("shared.rs", b"side\n" + dbg)
        self.stage("side.rs", dbg)
        self.git("commit", "--no-verify", "-qm", "test: side work checked on its own")
        self.base = self.git("rev-parse", "HEAD").stdout.strip()
        self.git("switch", "-q", "main")
        self.stage("shared.rs", b"main\n")
        self.git("commit", "-qm", "test: main work")
        self.git("merge", "--no-commit", "side", check=False)
        self.stage("shared.rs", b"main\nside\n" + dbg)
        self.git("commit", "--no-verify", "-qm", "Merge branch 'side'")
        result = self.ci()
        self.assertEqual(result.returncode, 0, result.stderr)
        merge = self.git("rev-parse", "HEAD").stdout.strip()
        self.git("reset", "-q", "--hard", "HEAD^")
        self.git("merge", "--no-commit", "side", check=False)
        self.stage("shared.rs", b"main\n" + b"=" * 7 + b"\nside\n")
        self.git("commit", "--no-verify", "-qm", "Merge branch 'side'")
        self.assertNotEqual(self.git("rev-parse", "HEAD").stdout.strip(), merge)
        result = self.ci()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("shared.rs:2: merge-conflict marker", result.stderr)
        self.assertNotIn("side.rs", result.stderr.replace("shared.rs", ""))

    def test_fake_merge_on_ordinary_commit_fails_locally_and_in_ci(self):
        self.stage("source", b"text\n")
        self.assertNotEqual(self.git("commit", "-qm", "Merge branch 'fake'", check=False).returncode, 0)
        self.git("commit", "--no-verify", "-qm", "Merge branch 'fake'")
        self.assertNotEqual(self.ci().returncode, 0)

    def test_ci_rejects_a_commit_that_removes_a_wire_variant(self):
        def enum(*variants):
            body = "".join(f"    {variant},\n" for variant in variants)
            return ("#[derive(Clone, Serialize, Deserialize)]\n"
                    f"pub enum Lifetime {{\n{body}}}\n").encode()

        os.makedirs(self.root / "crates/x/src")
        self.stage("crates/x/src/lib.rs", enum("Once", "Task", "Until"))
        self.git("commit", "--no-verify", "-qm", "test: a stored enum")
        self.base = self.git("rev-parse", "HEAD").stdout.strip()
        self.stage("crates/x/src/lib.rs", enum("Once", "Until"))
        self.git("commit", "--no-verify", "-qm", "test: drop a variant")
        result = self.ci()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("enum Lifetime no longer has Task", result.stderr)

        # The same removal, named with its reason in the commit that makes it.
        self.git("reset", "-q", "--hard", "HEAD^")
        self.stage("crates/x/src/lib.rs", enum("Once", "Until"))
        self.stage("tools/policy/wire_enum_breaks.toml",
                   b'[[break]]\nfile = "crates/x/src/lib.rs"\nenum = "Lifetime"\n'
                   b'reason = "never stored"\n')
        self.git("commit", "--no-verify", "-qm", "test: drop a variant on purpose")
        result = self.ci()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_ci_charges_a_merge_only_with_its_wire_resolution(self):
        def enum(*variants):
            body = "".join(f"    {variant},\n" for variant in variants)
            return ("#[derive(Clone, Serialize, Deserialize)]\n"
                    f"pub enum Lifetime {{\n{body}}}\n").encode()

        os.makedirs(self.root / "crates/x/src")
        self.stage("crates/x/src/lib.rs", enum("Once", "Task"))
        self.git("commit", "--no-verify", "-qm", "test: a stored enum")
        self.git("switch", "-qc", "side")
        self.stage("crates/x/src/lib.rs", enum("Once", "Task", "Until"))
        self.git("commit", "--no-verify", "-qm", "test: side work checked on its own")
        self.base = self.git("rev-parse", "HEAD").stdout.strip()
        self.git("switch", "-q", "main")
        self.stage("crates/x/src/other.rs", b"pub fn other() {}\n")
        self.git("commit", "--no-verify", "-qm", "test: main work")
        self.git("merge", "--no-commit", "side", check=False)
        self.git("commit", "--no-verify", "-qm", "Merge branch 'side'")
        result = self.ci()
        self.assertEqual(result.returncode, 0, result.stderr)

        # A resolution that drops a variant the merged-in side added.
        self.git("reset", "-q", "--hard", "HEAD^")
        self.git("merge", "--no-commit", "side", check=False)
        self.stage("crates/x/src/lib.rs", enum("Once", "Task"))
        self.git("commit", "--no-verify", "-qm", "Merge branch 'side'")
        result = self.ci()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("enum Lifetime no longer has Until", result.stderr)

    def test_a_merge_commit_passes_the_pre_commit_checks(self):
        marker = self.root / "merge-judged"
        self.judging_pre_commit("exit 0\n")
        self.topic_change()
        self.git("merge", "--no-ff", "-m", "test: merge topic", "topic")
        self.assertTrue(marker.exists(), "the merge commit passed no pre-commit judgement")

    def test_a_refused_judgement_aborts_the_merge(self):
        self.judging_pre_commit("exit 1\n")
        self.topic_change()
        merged = self.git("merge", "--no-ff", "-m", "test: merge topic", "topic", check=False)
        self.assertNotEqual(0, merged.returncode, "the merge committed past a refused judgement")

    def judging_pre_commit(self, verdict):
        """A pre-commit that notes it was asked, then ends with ``verdict``."""
        pre = self.root / ".githooks/pre-commit"
        pre.write_text(
            "#!/bin/sh\n"
            'echo ran > "$(git rev-parse --show-toplevel)/merge-judged"\n' + verdict
        )
        pre.chmod(0o755)

    def topic_change(self):
        """``topic`` and ``main`` each move, so their merge is a merge commit."""
        self.git("checkout", "-qb", "topic")
        (self.root / "topic.txt").write_text("topic\n")
        self.git("add", "--", "topic.txt")
        self.git("commit", "--no-verify", "-qm", "test: topic change")
        self.git("checkout", "-q", "main")
        (self.root / "main.txt").write_text("main\n")
        self.git("add", "--", "main.txt")
        self.git("commit", "--no-verify", "-qm", "test: main change")

    def test_installer_preserves_unrelated_hooks_and_is_idempotent(self):
        self.assertIn("verified", self.run_installer().stdout)
        self.assertEqual(self.git("config", "--get", "merge.generated.driver").stdout.strip(),
                         ".githooks/merge-generated whole %O %A %B %P %L")
        self.assertEqual(self.git("config", "--get", "merge.generated-blocks.driver").stdout.strip(),
                         ".githooks/merge-generated blocks %O %A %B %P %L")
        self.assertIn("verified", self.run_installer().stdout)
        self.git("config", "--local", "core.hooksPath", "custom-hooks")
        custom = self.root / "custom-hooks"
        custom.mkdir()
        hook = custom / "commit-msg"
        hook.write_text("user hook\n")
        result = self.run_installer(check=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.git("config", "--get", "core.hooksPath").stdout.strip(), "custom-hooks")
        self.assertEqual(hook.read_text(), "user hook\n")

    def test_installer_preserves_custom_default_hook(self):
        self.git("config", "--unset", "core.hooksPath")
        hook = self.root / ".git/hooks/commit-msg"
        hook.write_text("user hook\n")
        self.assertNotEqual(self.run_installer(check=False).returncode, 0)
        self.assertEqual(hook.read_text(), "user hook\n")
        self.assertNotEqual(self.git("config", "--get", "core.hooksPath", check=False).returncode, 0)

    def test_worktree_install_does_not_change_common_configuration(self):
        self.git("config", "extensions.worktreeConfig", "true")
        self.git("config", "--local", "core.hooksPath", str(self.root / ".githooks"))
        linked = self.root.parent / "linked"
        self.git("worktree", "add", "-qb", "linked", str(linked))
        self.assertIn("--worktree", self.run_installer(root=linked).stdout)
        self.assertEqual(self.git("config", "--local", "--get", "core.hooksPath").stdout.strip(), str(self.root / ".githooks"))
        configured = subprocess.check_output(["git", "-C", str(linked), "config", "--get", "core.hooksPath"], text=True).strip()
        self.assertEqual(configured, ".githooks")


    def test_the_staged_package_is_what_the_commit_stages_not_the_worktree(self):
        """The hook compiles the package the commit stages, never an unstaged edit of it."""
        package = self.root / "apps/tl/one"
        package.mkdir(parents=True)
        (package / "app.tl").write_text("view one() { }\n")
        self.git("add", "--", "apps/tl/one/app.tl")
        self.git("commit", "--no-verify", "-qm", "test: a package")
        # The commit stages one version; the worktree then holds another, unstaged.
        (package / "app.tl").write_text("view staged() { }\n")
        self.git("add", "--", "apps/tl/one/app.tl")
        (package / "app.tl").write_text("view unstaged() { }\n")
        out = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, out)
        helper = ROOT / "tools/hooks/staged_package.sh"
        result = subprocess.run(
            [shutil.which("bash"), str(helper), "apps/tl/one", str(out)],
            cwd=self.root,
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((out / "apps/tl/one/app.tl").read_text(), "view staged() { }\n")

    def test_an_answer_is_written_to_both_where_no_edit_is_unstaged_and_to_neither_where_one_is(self):
        """The formatter's answer lands in the index and the working file, or in neither."""
        package = self.root / "apps/tl/one"
        package.mkdir(parents=True)
        (package / "app.tl").write_text("view one() { }\n")
        self.git("add", "--", "apps/tl/one/app.tl")
        self.git("commit", "--no-verify", "-qm", "test: a package")
        helper = ROOT / "tools/hooks/restage_package.sh"
        # The commit stages a formatted answer while the working file still holds the old text
        # that was staged first: both are the same, so both take the answer.
        (package / "app.tl").write_text("view formatted() { }\n")
        self.git("add", "--", "apps/tl/one/app.tl")
        out = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, out)
        (out / "apps/tl/one").mkdir(parents=True)
        (out / "apps/tl/one/app.tl").write_text("view formatted() { }\n")
        result = subprocess.run(
            [shutil.which("bash"), str(helper), "apps/tl/one", str(out)],
            cwd=self.root, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        # A file with an unstaged edit is rewritten nowhere, and is named.
        (package / "app.tl").write_text("view unstaged() { }\n")
        (out / "apps/tl/one/app.tl").write_text("view answer() { }\n")
        result = subprocess.run(
            [shutil.which("bash"), str(helper), "apps/tl/one", str(out)],
            cwd=self.root, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn("apps/tl/one/app.tl", result.stdout)
        self.assertEqual((package / "app.tl").read_text(), "view unstaged() { }\n")
        staged = self.git("show", ":apps/tl/one/app.tl").stdout
        self.assertEqual(staged, "view formatted() { }\n")

    def test_an_answer_keeps_the_files_mode(self):
        """A formatted file stays as executable as it was, in the index and on disk."""
        package = self.root / "apps/tl/one"
        package.mkdir(parents=True)
        (package / "app.tl").write_text("view one() { }\n")
        (package / "run.tl").write_text("view run() { }\n")
        (package / "run.tl").chmod(0o755)
        self.git("add", "--", "apps/tl/one")
        self.git("commit", "--no-verify", "-qm", "test: a package")
        out = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, out)
        (out / "apps/tl/one").mkdir(parents=True)
        (out / "apps/tl/one/app.tl").write_text("view formatted() { }\n")
        (out / "apps/tl/one/run.tl").write_text("view ran() { }\n")
        result = subprocess.run(
            [shutil.which("bash"), str(ROOT / "tools/hooks/restage_package.sh"), "apps/tl/one", str(out)],
            cwd=self.root, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((package / "app.tl").read_text(), "view formatted() { }\n")
        modes = {
            line.split("\t")[1]: line.split()[0]
            for line in self.git("ls-files", "-s", "--", "apps/tl/one").stdout.splitlines()
        }
        self.assertEqual(modes, {"apps/tl/one/app.tl": "100644", "apps/tl/one/run.tl": "100755"})
        self.assertEqual((package / "app.tl").stat().st_mode & 0o777, 0o644)
        self.assertEqual((package / "run.tl").stat().st_mode & 0o777, 0o755)
        self.assertEqual(self.git("diff", "--name-only").stdout, "", "the working files match the index")

    def test_a_staged_view_change_keeps_every_other_views_id(self):
        """The ids generator reads the ids the person's lock holds, not only the commit's copy."""
        package = self.root / "apps/tl/one"
        package.mkdir(parents=True)
        (package / "views.tl").write_text("view one() { }\nview two() { }\n")
        (package / "app.ids").write_text(IDS_HEADER + "one = aaaaaaaa\ntwo = bbbbbbbb\n")
        self.git("add", "--", "apps/tl/one")
        self.git("commit", "--no-verify", "-qm", "test: a package with its ids")
        # The person adds a view and writes its id by hand; the commit stages the view and the
        # lock from before it, as a mixed reset or a forgotten `git add` leaves them.
        (package / "views.tl").write_text("view one() { }\nview two() { }\nview three() { }\n")
        (package / "app.ids").write_text(
            IDS_HEADER + "one = aaaaaaaa\ntwo = bbbbbbbb\nthree = cccccccc\n")
        self.git("add", "--", "apps/tl/one/views.tl")
        out = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, out)
        result = subprocess.run(
            [shutil.which("bash"), str(ROOT / "tools/hooks/staged_ids_package.sh"),
             "apps/tl/one", str(out)],
            cwd=self.root, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((out / "apps/tl/one/views.tl").read_text(),
                         "view one() { }\nview two() { }\nview three() { }\n")
        self.assertEqual(lock_ids(out / "apps/tl/one/app.ids"),
                         {"one": "aaaaaaaa", "two": "bbbbbbbb", "three": "cccccccc"})
        # An entry the commit stages is the one it lands.
        (package / "app.ids").write_text(IDS_HEADER + "one = aaaaaaaa\ntwo = dddddddd\n")
        self.git("add", "--", "apps/tl/one/app.ids")
        (package / "app.ids").write_text(
            IDS_HEADER + "one = aaaaaaaa\ntwo = bbbbbbbb\nthree = cccccccc\n")
        result = subprocess.run(
            [shutil.which("bash"), str(ROOT / "tools/hooks/staged_ids_package.sh"),
             "apps/tl/one", str(out)],
            cwd=self.root, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(lock_ids(out / "apps/tl/one/app.ids"),
                         {"one": "aaaaaaaa", "two": "dddddddd", "three": "cccccccc"})

    def test_the_merged_lock_keeps_an_id_neither_lock_may_hand_out_again(self):
        """A name only the working lock retired stays retired in the copy the generator reads."""
        staged = self.root / "staged.ids"
        working = self.root / "working.ids"
        staged.write_text(IDS_HEADER + "one = aaaaaaaa\n")
        working.write_text(IDS_HEADER + "one = aaaaaaaa\n\n# retired\nold = bbbbbbbb\n")
        result = subprocess.run(
            ["python3", str(ROOT / "tools/hooks/merge_ids_lock.py"), str(staged), str(working)],
            capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("# retired\nold = bbbbbbbb\n", result.stdout)

    def test_the_answer_for_the_generated_lock_lands_over_a_working_edit(self):
        """The lock a commit's sources give is written whatever the working lock held."""
        package = self.root / "apps/tl/one"
        package.mkdir(parents=True)
        (package / "app.tl").write_text("view one() { }\n")
        (package / "app.ids").write_text(IDS_HEADER + "one = aaaaaaaa\n")
        self.git("add", "--", "apps/tl/one")
        self.git("commit", "--no-verify", "-qm", "test: a package")
        answer = IDS_HEADER + "one = aaaaaaaa\ntwo = bbbbbbbb\n"
        (package / "app.ids").write_text(IDS_HEADER + "one = aaaaaaaa\ntwo = cccccccc\n")
        out = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, out)
        (out / "apps/tl/one").mkdir(parents=True)
        (out / "apps/tl/one/app.tl").write_text("view one() { }\n")
        (out / "apps/tl/one/app.ids").write_text(answer)
        result = subprocess.run(
            [shutil.which("bash"), str(ROOT / "tools/hooks/restage_package.sh"),
             "apps/tl/one", str(out), "apps/tl/one/app.ids"],
            cwd=self.root, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((package / "app.ids").read_text(), answer)
        self.assertEqual(self.git("show", ":apps/tl/one/app.ids").stdout, answer)

    def test_an_answer_that_changes_nothing_keeps_a_working_edit_silently(self):
        """A file the answer leaves alone is not the formatter's to refuse or to rewrite."""
        package = self.root / "apps/tl/one"
        package.mkdir(parents=True)
        (package / "app.tl").write_text("view one() { }\n")
        (package / "notes.tl").write_text("view notes() { }\n")
        self.git("add", "--", "apps/tl/one")
        self.git("commit", "--no-verify", "-qm", "test: a package")
        (package / "notes.tl").write_text("view notes() { }\nview more() { }\n")
        out = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, out)
        (out / "apps/tl/one").mkdir(parents=True)
        (out / "apps/tl/one/app.tl").write_text("view formatted() { }\n")
        (out / "apps/tl/one/notes.tl").write_text("view notes() { }\n")
        result = subprocess.run(
            [shutil.which("bash"), str(ROOT / "tools/hooks/restage_package.sh"),
             "apps/tl/one", str(out)],
            cwd=self.root, capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((package / "notes.tl").read_text(),
                         "view notes() { }\nview more() { }\n")
        self.assertEqual((package / "app.tl").read_text(), "view formatted() { }\n")

@unittest.skipIf(
    any(Path(p).exists() for p in ("/opt/homebrew/bin/python3", "/usr/local/bin/python3")),
    "the hook looks at these by absolute path, so this machine always has a python3 for it",
)
class HookPythonTests(unittest.TestCase):
    """The hooks' Python is found without setup on a machine with no python3 at all."""

    def run_hook_python(self, with_uv):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        bin_dir = Path(temporary.name) / "bin"
        bin_dir.mkdir()
        # Only what sourcing needs, and no python3: the machine's own directories may hold one.
        for tool in ("dirname",):
            (bin_dir / tool).symlink_to(shutil.which(tool))
        python_dir = Path(sys.executable).resolve().parent
        if with_uv:
            uv = bin_dir / "uv"
            uv.write_text(f'#!/bin/sh\n[ "$1 $2" = "python find" ] && echo {python_dir / "python3"} && exit 0\nexit 2\n')
            uv.chmod(0o755)
        script = '. "$1"; command -v python3; python3 -I -c "import tomllib"'
        return subprocess.run(
            [shutil.which("bash"), "-euc", script, "hook", str(ROOT / ".githooks/python.sh")],
            env={"PATH": str(bin_dir), "HOME": temporary.name},
            capture_output=True,
            text=True,
        )

    def test_uvs_python_is_used_where_no_python3_is_on_path(self):
        result = self.run_hook_python(with_uv=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(), str(Path(sys.executable).resolve().parent / "python3"))

    def test_no_python_and_no_uv_stops_the_hook_saying_what_to_install(self):
        result = self.run_hook_python(with_uv=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("install uv", result.stderr)


if __name__ == "__main__":
    unittest.main()
