import json
import os
import re
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path


ROOT = Path(__file__).resolve().parents[2]
HOOK = ROOT / ".githooks" / "pre-commit"


class PreCommitMergeContentTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.git("init", "-q", "-b", "main")
        # Run the real hook explicitly below, not while constructing history.
        hooks = self.root / "empty-hooks"
        hooks.mkdir()
        self.git("config", "core.hooksPath", str(hooks))
        self.git("config", "commit.gpgsign", "false")
        hook = HOOK.read_text(encoding="utf-8")
        real_checks = {
            "tools/policy/check_source_content.py",
            "tools/policy/check_public_references.py",
            "tools/policy/added_line_policy.py",
        }
        # Keep the production hook and content/changed-line security checks.
        # Workspace/UI/interpreter inventories are unrelated to this tiny repo.
        for name in re.findall(r'python3 "\$root/([^"]+)"', hook):
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            if name in real_checks:
                shutil.copy2(ROOT / name, path)
            else:
                path.write_text("# Unrelated domain policy fixture.\n", encoding="utf-8")
        # The Rust lexer the changed-line allow check imports.
        lexer = self.root / "tools/policy/rust_source.py"
        lexer.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(ROOT / "tools/policy/rust_source.py", lexer)
        path = self.root / "scripts/check-workspace-complete.sh"
        path.parent.mkdir(parents=True)
        path.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
        path.chmod(0o755)
        path = self.root / ".githooks/pre-commit"
        path.parent.mkdir()
        shutil.copy2(HOOK, path)
        shutil.copy2(HOOK.parent / "python.sh", path.parent / "python.sh")

        # The old branch predates the exceptions policy and still has an asset
        # that main removed. Filtering inherited changes resurrects that asset
        # and removes the manifest, producing a tree no one intends to commit.
        (self.root / "obsolete.bin").write_bytes(b"\0obsolete")
        self.commit("test: establish old source tree")
        base = self.git("rev-parse", "HEAD").stdout.strip()
        self.git("rm", "obsolete.bin")
        (self.root / "inherited.bin").write_bytes(b"\0pinned asset")
        self.git("add", "inherited.bin")
        oid = self.git("rev-parse", ":inherited.bin").stdout.strip()
        self.manifest([{"path": "inherited.bin", "oid": oid,
                        "reason": "Required upstream fixture"}])
        # An inherited changed-line violation must remain outside the task's
        # filtered diff, while the whole-tree content audit still includes it.
        (self.root / "inherited.rs").write_text('fn main() { dbg!(1); }\n')
        self.commit("test: introduce pinned asset policy")
        self.git("checkout", "-qb", "task", base)
        (self.root / "task.txt").write_text("task source\n")
        self.commit("test: change task source")
        self.git("-c", "user.name=Test", "-c", "user.email=test@example.org",
                 "merge", "--no-commit", "main")

    def git(self, *args):
        return subprocess.run(["git", "-C", str(self.root), *args],
                              capture_output=True, text=True, check=True)

    def commit(self, message):
        self.git("add", "--", ".")
        self.git("-c", "user.name=Test", "-c", "user.email=test@example.org",
                 "commit", "-qm", message)

    def manifest(self, entries):
        path = self.root / "tools/policy/source_content_exceptions.json"
        path.write_text(json.dumps(entries) + "\n", encoding="utf-8")
        self.git("add", "--", str(path.relative_to(self.root)))

    def run_hook(self):
        before = self.git("write-tree").stdout
        result = subprocess.run(["bash", str(self.root / ".githooks/pre-commit")],
                                cwd=self.root, capture_output=True, text=True)
        self.assertEqual(self.git("write-tree").stdout, before,
                         "the real candidate index must not be modified")
        return result

    def test_merge_audits_real_tree_before_filtering_inherited_manifest(self):
        self.assertNotIn("tools/policy/source_content_exceptions.json",
                         self.git("ls-tree", "-r", "--name-only", "HEAD").stdout)
        self.assertIn("tools/policy/source_content_exceptions.json",
                      self.git("ls-files").stdout)
        result = self.run_hook()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_merge_rejects_new_staged_binary_even_with_exception(self):
        path = self.root / "new.bin"
        path.write_bytes(b"\0forbidden new asset")
        self.git("add", "new.bin")
        inherited = json.loads((self.root / "tools/policy/source_content_exceptions.json").read_text())
        oid = self.git("rev-parse", ":new.bin").stdout.strip()
        self.manifest(inherited + [{"path": "new.bin", "oid": oid,
                                    "reason": "A new pin cannot authorize new bytes"}])
        path.write_text("worktree bytes must not hide the staged binary\n")
        result = self.run_hook()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("new.bin: non-text content; new/modified non-text or non-LF blobs are forbidden",
                      result.stdout + result.stderr)

    def test_merge_still_rejects_task_changed_line_violations(self):
        path = self.root / "task.rs"
        path.write_text('fn main() { dbg!(2); }\n')
        self.git("add", "task.rs")
        result = self.run_hook()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("dbg!", result.stdout + result.stderr)


class PreCommitTilolangCompilerTests(unittest.TestCase):
    """A commit formats and locks the staged tilolang packages with this tree's compiler, and only
    with one this commit's build made: a binary an earlier build left in `target/` embeds an
    earlier device surface, so a package calling an action the tree has since gained is refused
    as one that does not exist. A build that fails leaves no compiler, and the commit is refused
    rather than carrying a stale generated file."""

    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.git("init", "-q", "-b", "main")
        hooks = self.root / "empty-hooks"
        hooks.mkdir()
        self.git("config", "core.hooksPath", str(hooks))
        self.git("config", "commit.gpgsign", "false")
        hook = HOOK.read_text(encoding="utf-8")
        for name in re.findall(r'python3 "\$root/([^"]+)"', hook):
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text("# Unrelated domain policy fixture.\n", encoding="utf-8")
        workspace = self.root / "scripts/check-workspace-complete.sh"
        workspace.parent.mkdir(parents=True, exist_ok=True)
        workspace.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
        workspace.chmod(0o755)
        installed = self.root / ".githooks/pre-commit"
        installed.parent.mkdir()
        shutil.copy2(HOOK, installed)
        shutil.copy2(HOOK.parent / "python.sh", installed.parent / "python.sh")
        # The hook writes the staged package and its formatter's answer back through these
        # scripts, so they are part of the tree it runs in.
        for name in re.findall(r'bash "\$root/(tools/hooks/[^"]+)"', hook):
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / name, path)
        # Which apps' entries the hook writes is read from this tree's own helper, not stubbed.
        shutil.copy2(ROOT / "tools/apps/fleet_fix.py", self.root / "tools/apps/fleet_fix.py")
        self.cargo = self.root / "fake-bin/cargo"
        self.cargo.parent.mkdir(exist_ok=True)
        self.marked = self.root / "marked"
        # The binary an earlier build left: if the hook runs it, it leaves a mark.
        self.window = self.root / "target/debug/tilolang"
        self.window.parent.mkdir(parents=True)
        self.script(self.window, "exit 71\n")
        self.stale = self.root / "target/tilolang-hook/debug/tilolang"
        self.stale.parent.mkdir(parents=True)
        self.script(self.stale, f"touch '{self.marked}'\n")
        self.commit("test: establish the tree")

    def git(self, *args):
        return subprocess.run(["git", "-C", str(self.root), *args],
                              capture_output=True, text=True, check=True)

    def script(self, path, body):
        path.write_text("#!/bin/sh\n" + body, encoding="utf-8")
        path.chmod(0o755)

    def commit(self, message):
        self.git("add", "--", ".")
        self.git("-c", "user.name=Test", "-c", "user.email=test@example.org",
                 "commit", "-qm", message)

    def cargo_saying(self, build):
        """A `cargo` that answers the target directory, and whose `build` is `build`'s body."""
        target = json.dumps({"target_directory": str(self.root / "target")})
        self.script(self.cargo, "if [ \"$1\" = metadata ]; then\n"
                                f"  printf '%s\\n' '{target}'\n"
                                "  exit 0\n"
                                "fi\n" + build)

    def run_hook(self):
        environment = dict(os.environ, XDG_CACHE_HOME=str(self.root / "cache"))
        environment["PATH"] = f"{self.cargo.parent}:{environment['PATH']}"
        return subprocess.run(["bash", str(self.root / ".githooks/pre-commit")],
                              cwd=self.root, capture_output=True, text=True,
                              env=environment)

    def commit_staged(self):
        """Run the real hook over the staged package, as a commit would."""
        return self.run_hook()

    def stage_package(self, rel="apps/tl/thing"):
        package = self.root / rel / "app.tl"
        package.parent.mkdir(parents=True)
        package.write_text('app so.tilo.thing "Thing"\n', encoding="utf-8")
        self.git("add", "--", rel)

    def offer_kept_compiler(self, system, machine):
        self.script(self.cargo.parent / "uname",
                    f'case "$1" in -s) echo {system};; -m) echo {machine};; *) exit 1;; esac\n')
        self.script(self.cargo.parent / "t", "exit 1\n")
        helper = self.root / "dist/dev/kept-builds.sh"
        helper.parent.mkdir(parents=True)
        self.script(helper, """set -eu
[ "$1 $2" = "fetch --index" ]
echo "$3" >> fetched
case "$3" in
  app-surfaces-tool-x86_64)
    [ ! -f no-catalogue ] || exit 1
    dir="$4/target/app-surfaces-tool/x86_64" ;;
  session-cli) dir="$4/target/session-pieces/cli" ;;
  *) exit 1 ;;
esac
mkdir -p "$dir"
printf '#!/bin/sh\\ntouch "%s/used-kept"\\n' "$PWD" > "$dir/tilolang"
chmod +x "$dir/tilolang"
""")

    def test_linux_x86_64_reuses_the_kept_compiler(self):
        self.offer_kept_compiler("Linux", "x86_64")
        self.cargo_saying("exit 1\n")
        self.stage_package()
        result = self.commit_staged()
        self.assertEqual(0, result.returncode, result.stdout + result.stderr)
        self.assertTrue((self.root / "used-kept").exists())
        self.assertFalse(self.marked.exists())

        self.assertEqual((self.root / "fetched").read_text().splitlines(), ["app-surfaces-tool-x86_64"])

    def test_download_survives_app_edits_but_not_changed_compiler_inputs(self):
        self.offer_kept_compiler("Linux", "x86_64")
        self.cargo_saying("exit 1\n")
        for package in ("one", "two"):
            self.stage_package(f"apps/tl/{package}")
            result = self.run_hook()
            self.assertEqual(0, result.returncode, result.stderr)
            (self.root / "used-kept").unlink()
        fetched = self.root / "fetched"
        self.assertEqual(len(fetched.read_text().splitlines()), 1)
        source = self.root / "vendor/parser/keywords.txt"
        source.parent.mkdir(parents=True)
        source.write_text("updated\n")
        self.git("add", "vendor")
        result = self.run_hook()
        self.assertEqual(0, result.returncode, result.stderr)
        self.assertEqual(len(fetched.read_text().splitlines()), 2)

    def test_session_compiler_when_the_catalogue_compiler_is_unavailable(self):
        self.offer_kept_compiler("Linux", "x86_64")
        (self.root / "no-catalogue").touch()
        self.cargo_saying("exit 1\n")
        self.stage_package()
        result = self.commit_staged()
        self.assertEqual(0, result.returncode, result.stdout + result.stderr)
        self.assertTrue((self.root / "used-kept").exists())
        self.assertFalse(self.marked.exists())

    def test_linux_arm_does_not_fetch_an_x86_compiler_when_the_native_build_fails(self):
        self.offer_kept_compiler("Linux", "aarch64")
        self.cargo_saying("echo 'native compiler failed' >&2\nexit 1\n")
        self.stage_package()
        result = self.commit_staged()
        self.assertNotEqual(0, result.returncode)
        self.assertIn("native compiler failed", result.stderr)
        self.assertFalse((self.root / "fetched").exists())
        self.assertFalse(self.marked.exists())

    def test_no_kept_compiler_builds_with_t_only_for_matching_inputs(self):
        self.offer_kept_compiler("Linux", "x86_64")
        self.script(self.root / "dist/dev/kept-builds.sh", "exit 1\n")
        self.script(self.cargo.parent / "t", r"""set -eu
test "$1 $2 $3" = "outputs app-surfaces-tool-x86_64 --to"
dir="$4/target/app-surfaces-tool/x86_64"
mkdir -p "$dir"
printf '#!/bin/sh\ntouch "%s/used-current"\n' "$PWD" > "$dir/tilolang"
chmod +x "$dir/tilolang"
""")
        self.cargo_saying("exit 1\n")
        self.stage_package()
        original = self.window.read_bytes()
        result = self.commit_staged()
        self.assertEqual(0, result.returncode, result.stdout + result.stderr)
        (self.root / "used-current").unlink()
        self.assertEqual(original, self.window.read_bytes())
        (self.root / "Cargo.lock").write_text("unstaged change\n")
        self.assertNotEqual(0, self.commit_staged().returncode)
        self.assertFalse((self.root / "used-current").exists())

    def test_native_checks_leave_the_window_compiler_alone(self):
        self.stage_package()
        original = self.window.read_bytes()
        self.cargo_saying(r"""set -eu
test "$CARGO_PROFILE_DEV_DEBUG" = 0
test "$1" = build
case " $* " in *" --locked "*) ;; *) exit 1;; esac
case " $* " in *" --no-default-features "*) ;; *) exit 1;; esac
while [ "$1" != --target-dir ]; do shift; done
test "$2" = "$PWD/target/tilolang-hook"
test ! -e "$2/debug/tilolang"
printf '#!/bin/sh\ntouch "%s/used-headless"\n' "$PWD" > "$2/debug/tilolang"
chmod +x "$2/debug/tilolang"
""")
        # A build without artifact messages must find its own output, even on reuse.
        for _ in range(2):
            result = self.run_hook()
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(self.window.read_bytes(), original)
            self.assertTrue((self.root / "used-headless").exists())
            (self.root / "used-headless").unlink()
            self.cargo_saying("exit 72\n")

    def test_compiler_reuse_follows_the_staged_inputs_and_rejects_worktree_drift(self):
        self.stage_package()
        source = self.root / "crates/compiler/src/keywords.txt"
        source.parent.mkdir(parents=True)
        source.write_text("// first version\n", encoding="utf-8")
        self.git("add", "crates")
        builds = self.root / "builds"
        self.cargo_saying(f"""echo built >> '{builds}'
printf '#!/bin/sh\\nexit 0\\n' > '{self.stale}'
chmod +x '{self.stale}'
echo '{{"reason":"compiler-artifact","executable":"{self.stale}"}}'
""")

        def check(expected):
            result = self.run_hook()
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(len(builds.read_text().splitlines()), expected)

        check(1)
        check(1)
        source.write_text("// staged revision\n", encoding="utf-8")
        self.git("add", "crates")
        check(2)
        source.write_text("// unstaged change\n", encoding="utf-8")
        check(3)
        self.git("restore", "--", "crates")
        check(4)
        check(4)
        (source.parent / "extra.txt").touch()
        check(5)

    def test_a_build_that_fails_uses_no_binary_an_earlier_build_left_and_refuses(self):
        self.cargo_saying("printf '%s\\n' 'error: the build cannot run' >&2\nexit 1\n")
        self.stage_package()
        result = self.commit_staged()
        self.assertNotEqual(0, result.returncode, result.stdout + result.stderr)
        self.assertFalse(self.marked.exists(),
                         "the hook ran a compiler its own build did not make")
        self.assertIn("cannot format the staged .tl files", result.stderr)
        self.assertIn("couldn't build the generator to write the staged packages' app.ids",
                      result.stderr)

    def test_a_build_that_names_no_binary_leaves_none_to_be_taken_for_one(self):
        # A front end may answer a cached build without artifact messages; the binary an earlier
        # build left is not this build's, and is gone before this one runs. With no binary of
        # this build's there is no generator, so the commit is refused.
        self.cargo_saying("printf '%s\\n' '{\"reason\":\"build-finished\",\"success\":true}'\n"
                          "exit 0\n")
        self.stage_package()
        result = self.commit_staged()
        self.assertNotEqual(0, result.returncode, result.stdout + result.stderr)
        self.assertFalse(self.marked.exists(),
                         "the hook ran a compiler its own build did not make")
        self.assertIn("the build left no formatter in target/", result.stderr)
        self.assertIn("couldn't build the generator to write the staged packages' app.ids",
                      result.stderr)

    def test_a_catalogue_the_generator_cannot_write_refuses_the_commit(self):
        # The catalogue is generated and committed; a commit that changes a widget source
        # cannot land without the regenerated file, so a generator that fails refuses it.
        self.cargo_saying("exit 1\n")
        widget = self.root / "crates/ui/ui-base/src/a.rs"
        widget.parent.mkdir(parents=True)
        widget.write_text("// a widget\n", encoding="utf-8")
        self.git("add", "--", str(widget.relative_to(self.root)))
        result = self.commit_staged()
        self.assertNotEqual(0, result.returncode, result.stdout + result.stderr)
        self.assertIn("couldn't regenerate crates/ui/ui-graph/components.json", result.stderr)
        self.assertIn("t fix ui-graph", result.stderr)

    def test_a_staged_apps_entry_is_written_and_staged(self):
        compiler = self.root / "fresh/tilolang"
        compiler.parent.mkdir()
        self.script(compiler, "case \"$1\" in\n"
                              "  describe) printf '{}\\n' > \"$2/fleet.json\" ;;\n"
                              "  *) exit 0 ;;\n"
                              "esac\n")
        self.cargo_saying(
            "printf '%s\\n' '{\"reason\":\"compiler-artifact\",\"executable\":\""
            f"{compiler}" + "\"}'\n"
            "exit 0\n")
        self.stage_package()
        result = self.commit_staged()
        self.assertEqual(0, result.returncode, result.stdout + result.stderr)
        self.assertIn("catalogue entries: wrote 1", result.stderr)
        staged = self.git("diff", "--cached", "--name-only").stdout.splitlines()
        self.assertIn("apps/tl/thing/fleet.json", staged)
        self.assertEqual((self.root / "apps/tl/thing/fleet.json").read_text(), "{}\n")

    def test_an_entry_the_compiler_cannot_write_refuses_the_commit(self):
        compiler = self.root / "fresh/tilolang"
        compiler.parent.mkdir()
        self.script(compiler, "case \"$1\" in\n"
                              "  describe) printf '%s\\n' 'the app does not compile' >&2; exit 1 ;;\n"
                              "  *) exit 0 ;;\n"
                              "esac\n")
        self.cargo_saying(
            "printf '%s\\n' '{\"reason\":\"compiler-artifact\",\"executable\":\""
            f"{compiler}" + "\"}'\n"
            "exit 0\n")
        self.stage_package()
        result = self.commit_staged()
        self.assertNotEqual(0, result.returncode, result.stdout + result.stderr)
        self.assertIn("couldn't write apps/tl/thing/fleet.json", result.stderr)
        self.assertIn("tilolang describe apps/tl/thing --fleet --write", result.stderr)

    def test_darwin_uses_the_native_compiler_even_on_x86_64(self):
        self.offer_kept_compiler("Darwin", "x86_64")
        fresh = self.root / "fresh/tilolang"
        fresh.parent.mkdir()
        self.script(fresh, f"touch '{self.root / 'fresh-marked'}'\n")
        self.cargo_saying(
            "printf '%s\\n' '{\"reason\":\"compiler-artifact\",\"executable\":\""
            f"{fresh}" + "\"}'\n"
            "exit 0\n")
        self.stage_package()
        result = self.commit_staged()
        self.assertEqual(0, result.returncode, result.stdout + result.stderr)
        self.assertTrue((self.root / "fresh-marked").exists())
        self.assertFalse((self.root / "fetched").exists())
        self.assertFalse(self.marked.exists())

    def test_the_hook_checks_a_staged_package_against_the_tree_it_staged_from(self):
        # The staged copy is outside the checkout, so the check names the tree it came from:
        # without it the copy is compared with nothing and the commit would land. The examples
        # are packages as the built-in apps are, and the refusal is shown whole, not as its
        # last line.
        compiler = self.root / "fresh/tilolang"
        compiler.parent.mkdir()
        recorded = self.root / "recorded-argv"
        recorded_index = self.root / "recorded-index"
        self.script(compiler,
                    "if [ \"$1\" = check ]; then\n"
                    f"  printf '%s\\n' \"$@\" >> '{recorded}'\n"
                    f"  printf '%s' \"${{GIT_INDEX_FILE-}}\" > '{recorded_index}'\n"
                    "  for a in \"$@\"; do\n"
                    "    [ \"$a\" = --checkout ] && "
                    "{ printf 'two apps share an id\\nand a second clash\\n' >&2; exit 1; }\n"
                    "  done\n"
                    "fi\n"
                    "exit 0\n")
        self.cargo_saying(
            "printf '%s\\n' '{\"reason\":\"compiler-artifact\",\"executable\":\""
            f"{compiler}" + "\"}'\n"
            "exit 0\n")
        self.stage_package()
        self.stage_package("examples/apps/example")
        result = self.commit_staged()
        self.assertNotEqual(0, result.returncode, result.stdout + result.stderr)
        self.assertIn("couldn't write apps/tl/thing/app.ids", result.stderr)
        self.assertIn("two apps share an id", result.stderr)
        self.assertIn("and a second clash", result.stderr)
        args = recorded.read_text(encoding="utf-8").splitlines()
        self.assertIn("--checkout", args)
        self.assertIn(str(self.root), args)
        self.assertIn("examples/apps/example", args)
        # The check reads the index this hook stages from, not the one git hands a hook.
        index = Path(recorded_index.read_text(encoding="utf-8"))
        self.assertTrue(index.is_file(), f"the check was handed the index {index}")
        self.assertEqual(index.resolve(),
                         (self.root / ".git/index").resolve())

    def stage_widget(self):
        widget = self.root / "crates/ui/ui-base/src/a.rs"
        widget.parent.mkdir(parents=True)
        widget.write_text("// a widget\n", encoding="utf-8")
        self.git("add", "--", str(widget.relative_to(self.root)))

    def with_t(self, fix):
        """This tree's t, whose `ui-graph` fix runs `fix` over the checkout it is given."""
        (self.root / "t.toml").write_text('[[check]]\nname = "ui-graph"\n', encoding="utf-8")
        self.git("add", "--", "t.toml")
        self.cargo_saying("exit 1\n")
        self.script(self.cargo.parent / "t", fix)

    def run_hook_with_t(self):
        environment = dict(os.environ)
        environment.pop("CARGO", None)
        environment["PATH"] = f"{self.cargo.parent}:{environment['PATH']}"
        return subprocess.run(["bash", str(self.root / ".githooks/pre-commit")],
                              cwd=self.root, capture_output=True, text=True,
                              env=environment)

    def test_a_catalogue_the_check_fix_cannot_write_refuses_the_commit(self):
        # t's own ui-graph fix writes the catalogue, keyed by what the generator reads; one that
        # fails refuses the commit rather than landing the stale file.
        self.with_t("printf 'the example did not build\\n' >&2\nexit 1\n")
        self.stage_widget()
        result = self.run_hook_with_t()
        self.assertNotEqual(0, result.returncode, result.stdout + result.stderr)
        self.assertIn("couldn't regenerate crates/ui/ui-graph/components.json", result.stderr)

    def test_the_check_fix_writes_the_catalogue_and_the_commit_stages_it(self):
        # The fix runs on the server and writes only what it changed here: the commit stages
        # the generated catalogue without building the example itself.
        self.with_t(f"printf '{{}}\\n' > '{self.root}/crates/ui/ui-graph/components.json'\n")
        (self.root / "crates/ui/ui-graph").mkdir(parents=True, exist_ok=True)
        (self.root / "crates/ui/ui-graph/components.json").write_text("old\n", encoding="utf-8")
        self.git("add", "--", "crates/ui/ui-graph/components.json")
        self.stage_widget()
        result = self.run_hook_with_t()
        self.assertIn("regenerated from the staged widget sources and staged", result.stderr)
        staged = self.git("diff", "--cached", "--name-only").stdout.splitlines()
        self.assertIn("crates/ui/ui-graph/components.json", staged)
        self.assertEqual((self.root / "crates/ui/ui-graph/components.json").read_text(), "{}\n")


if __name__ == "__main__":
    unittest.main()
