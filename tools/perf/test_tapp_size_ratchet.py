"""Tests of the tapp size ratchet (tools/perf/tapp_size_ratchet.py)."""

from __future__ import annotations

import json
import pathlib
import subprocess
import sys
import tempfile
import unittest

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import tapp_size_ratchet as ratchet  # noqa: E402

HEADER = """headroom = 0.01
architectures = ["x86_64", "aarch64"]

[fleet]
p50 = 2000000
p90 = 4000000
max = 6000000
"""
APPS = """
[apps."so.tilo.a"]
x86_64 = 1000000
aarch64 = 900000

[apps."so.tilo.b"]
x86_64 = 3000000
aarch64 = 2800000
"""
TEXT = HEADER + APPS
REASON = 'reason = "the toolkit gained guarded dictation"\nrun = 90210\n'
COLLECTION = {"so.tilo.a", "so.tilo.b"}


def budget(text: str = TEXT, **raises: str) -> ratchet.Budget:
    return ratchet.Budget(text, {f"{name}.toml": body for name, body in raises.items()})


def app_raise(app: str = "so.tilo.a", arch: str = "x86_64", added: int = 65536, reason: str = REASON) -> str:
    return f'{reason}[apps."{app}"]\n{arch} = {added}\n'


class Measure(unittest.TestCase):
    def package(self, sizes: dict[str, int], arch: str = "x86_64") -> pathlib.Path:
        """A directory shaped like package-apps.sh's output."""
        directory = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(lambda: subprocess.run(["rm", "-rf", str(directory)], check=False))
        (directory / "tapp").mkdir()
        apps = []
        for app, size in sizes.items():
            name = f"{app.rsplit('.', 1)[1]}-0.1.0-{arch}.tapp"
            (directory / "tapp" / name).write_bytes(b"\0" * size)
            apps.append({"id": app, "name": app.rsplit(".", 1)[1], "file": name})
        (directory / "index.json").write_text(json.dumps({"architecture": arch, "apps": apps}))
        return directory

    def test_an_app_at_its_budget_passes(self):
        status, lines = ratchet.measure(self.package({"so.tilo.a": 1_000_000}), budget(), "x86_64")
        self.assertEqual(status, 0, lines)
        self.assertIn("within its budget of 1000000", lines[0])

    def test_one_byte_over_the_budget_fails_and_names_the_raise(self):
        status, lines = ratchet.measure(self.package({"so.tilo.a": 1_000_001}), budget(), "x86_64")
        self.assertEqual(status, 1)
        self.assertIn("over its budget of 1000000 (+1)", lines[0])
        hint = lines[-1]
        self.assertIn("raises/<change>.toml", hint)
        self.assertIn('[apps."so.tilo.a"]', hint)
        # 1 % headroom on the 64 KiB grid: 1,048,576 is the next budget.
        self.assertIn("x86_64 = 48576", hint)
        # The raise is the rounded step; the growth measured is said beside it, so a byte over
        # never reads as 48 KiB grown.
        self.assertIn("+1 measured, rounded up to a 64 KiB step", hint)

    def test_a_raise_file_adds_to_the_budget(self):
        raised = budget(dictation=app_raise(added=1))
        self.assertEqual(ratchet.measure(self.package({"so.tilo.a": 1_000_001}), raised, "x86_64")[0], 0)

    def test_a_raise_for_the_other_architecture_does_not_count(self):
        raised = budget(dictation=app_raise(arch="aarch64", added=65536))
        self.assertEqual(ratchet.measure(self.package({"so.tilo.a": 1_000_001}), raised, "x86_64")[0], 1)

    def test_an_app_without_a_budget_fails(self):
        status, lines = ratchet.measure(self.package({"so.tilo.new": 500_000}), budget(), "x86_64")
        self.assertEqual(status, 1)
        self.assertIn('add [apps."so.tilo.new"] x86_64 = 524288', lines[0])

    def test_a_shrunk_app_prints_the_lower_budget(self):
        status, lines = ratchet.measure(self.package({"so.tilo.b": 1_000_000}), budget(), "x86_64")
        self.assertEqual(status, 0)
        self.assertIn('lower it: [apps."so.tilo.b"] x86_64 = 1048576', lines[0])

    def test_a_budget_the_full_run_did_not_build_fails(self):
        # A release of some apps measures only those; the size check builds them all, so there a
        # budget no app was measured against was written without a measurement.
        package = self.package({"so.tilo.a": 1_000_000})
        self.assertEqual(ratchet.measure(package, budget(), "x86_64")[0], 0)
        status, lines = ratchet.measure(package, budget(), "x86_64", every=True)
        self.assertEqual(status, 1)
        self.assertIn('error: so.tilo.b x86_64: has a budget but was not built, so nothing measured it; '
                      'build it or drop [apps."so.tilo.b"] x86_64', lines)
        both = self.package({"so.tilo.a": 1_000_000, "so.tilo.b": 3_000_000})
        self.assertEqual(ratchet.measure(both, budget(), "x86_64", every=True)[0], 0)

    def test_the_architecture_must_match(self):
        directory = self.package({"so.tilo.a": 10}, arch="aarch64")
        self.assertEqual(ratchet.measure(directory, budget(), "x86_64")[0], 1)

    def test_an_empty_package_run_fails(self):
        self.assertEqual(ratchet.measure(self.package({}), budget(), "x86_64")[0], 1)

    def test_one_app_over_its_budget_is_named_and_the_others_still_pass(self):
        failed: list[tuple[str, str]] = []
        status, lines = ratchet.measure(
            self.package({"so.tilo.a": 1_000_001, "so.tilo.b": 3_000_000}),
            budget(), "x86_64", failed=failed)
        self.assertEqual(status, 0, lines)
        self.assertEqual([name for name, _ in failed], ["a"])
        self.assertIn("over its size budget of 1000000 bytes (+1)", failed[0][1])
        self.assertIn("so.tilo.b x86_64: 3000000 bytes, within its budget of 3000000", lines)
        # A failing run's raise hint names every over-budget app at once; a per-app run has
        # none, because it is not failing.
        self.assertFalse(any("raises/" in line for line in lines), lines)

    def test_an_app_without_a_budget_is_named_not_failed(self):
        failed: list[tuple[str, str]] = []
        status, lines = ratchet.measure(self.package({"so.tilo.new": 500_000}),
                                        budget(), "x86_64", failed=failed)
        self.assertEqual(status, 0, lines)
        self.assertEqual([name for name, _ in failed], ["new"])
        self.assertIn("no size budget", failed[0][1])

    def test_a_whole_run_problem_still_fails_with_per_app_failures(self):
        failed: list[tuple[str, str]] = []
        status, _ = ratchet.measure(self.package({"so.tilo.a": 10}, arch="aarch64"),
                                    budget(), "x86_64", failed=failed)
        self.assertEqual(status, 1)
        self.assertEqual(failed, [])


def entries(sizes: dict[tuple[str, str], int], sequence: int = 805) -> dict:
    by_package: dict[str, list] = {}
    for (package, arch), size in sizes.items():
        by_package.setdefault(package, []).append(
            {"tapp_size_bytes": size, "released_at_unix": 2,
             "target": {"platform": "tilo-os", "architecture": arch}})
    return {"sequence": sequence, "entries": [{"package_id": package, "versions": versions}
                                              for package, versions in by_package.items()]}


class Fleet(unittest.TestCase):
    SIZES = {("so.tilo.a", "x86_64"): 990_000, ("so.tilo.b", "x86_64"): 2_900_000,
             ("so.tilo.a", "aarch64"): 890_000, ("so.tilo.b", "aarch64"): 2_700_000,
             ("so.tilo.runtime", "x86_64"): 11_776, ("so.tilo.withdrawn", "x86_64"): 3_264_512}

    def test_only_budgeted_apps_count_and_the_rest_are_named(self):
        status, lines = ratchet.fleet(entries(self.SIZES), budget())
        self.assertEqual(status, 0, lines)
        self.assertIn("not counted: so.tilo.runtime, so.tilo.withdrawn", lines[1])
        self.assertIn("fleet x86_64: 2 apps, 3890000 bytes in all", lines)
        # Nearest rank: the median of two apps is the smaller.
        self.assertIn("fleet x86_64 p50: 990000 bytes, within the KPI target 2000000", lines)

    def test_the_newest_version_is_measured(self):
        index = entries(self.SIZES)
        index["entries"][0]["versions"].append(
            {"tapp_size_bytes": 1_500_000, "released_at_unix": 1,
             "target": {"platform": "tilo-os", "architecture": "x86_64"}})
        self.assertEqual(ratchet.fleet(index, budget())[0], 0)

    def test_a_statistic_over_its_target_fails(self):
        sizes = {**self.SIZES, ("so.tilo.a", "x86_64"): 2_100_000}
        roomy = TEXT.replace("x86_64 = 1000000", "x86_64 = 3000000")
        status, lines = ratchet.fleet(entries(sizes), budget(roomy))
        self.assertEqual(status, 1)
        self.assertTrue(any(line.startswith("error: fleet x86_64 p50: 2100000 bytes is over its ceiling of 2000000")
                            for line in lines), lines)

    def test_an_interim_ceiling_holds_a_missed_target(self):
        sizes = {**self.SIZES, ("so.tilo.a", "x86_64"): 2_100_000}
        roomy = (HEADER + "\n[fleet.interim.x86_64]\np50 = 2228224\n"
                 + APPS.replace("x86_64 = 1000000", "x86_64 = 3000000"))
        status, lines = ratchet.fleet(entries(sizes), budget(roomy))
        self.assertEqual(status, 0, lines)
        self.assertIn("fleet x86_64 p50: 2100000 bytes, KPI target 2000000 not met yet; held to 2228224; "
                      "lower it: [fleet.interim.x86_64] p50 = 2162688, without its raise files", lines)

    def test_an_interim_ceiling_whose_target_holds_asks_to_be_removed(self):
        text = HEADER + "\n[fleet.interim.x86_64]\np50 = 2228224\n" + APPS
        _, lines = ratchet.fleet(entries(self.SIZES), budget(text))
        self.assertIn("fleet x86_64 p50: 990000 bytes meets the KPI target 2000000; "
                      "remove [fleet.interim.x86_64] p50", lines)

    def test_a_published_app_over_its_budget_fails(self):
        sizes = {**self.SIZES, ("so.tilo.b", "aarch64"): 2_800_001}
        self.assertEqual(ratchet.fleet(entries(sizes), budget())[0], 1)

    def test_an_architecture_with_no_budgeted_app_fails(self):
        sizes = {key: size for key, size in self.SIZES.items() if key[1] == "x86_64"}
        status, lines = ratchet.fleet(entries(sizes), budget())
        self.assertEqual(status, 1)
        self.assertIn("error: aarch64: the registry lists none of the budgeted apps", lines)

    def test_the_release_commit_is_the_newest_versions_source(self):
        old, new = "a" * 40, "b" * 40
        versions = [{"version": f"0.1.1+g{old}", "released_at_unix": 1},
                    {"version": f"0.1.2+g{new}", "released_at_unix": 2}]
        self.assertEqual(ratchet.release_commit(versions), new)

    def test_a_version_without_its_source_commit_fails(self):
        with self.assertRaises(ValueError):
            ratchet.release_commit([{"version": "0.1.2", "released_at_unix": 2}])

    def test_an_unpublished_app_is_named_not_counted(self):
        sizes = {key: size for key, size in self.SIZES.items() if key != ("so.tilo.b", "aarch64")}
        status, lines = ratchet.fleet(entries(sizes), budget())
        self.assertEqual(status, 0, lines)
        self.assertIn("aarch64: not published yet, not counted: so.tilo.b", lines)


class CheckBudget(unittest.TestCase):
    def test_an_unchanged_budget_passes(self):
        self.assertEqual(ratchet.check(budget(), budget(), COLLECTION), [])

    def test_a_raised_budget_without_a_raise_file_fails(self):
        after = budget(TEXT.replace("x86_64 = 1000000", "x86_64 = 1000001"))
        problems = ratchet.check(budget(), after, COLLECTION)
        self.assertEqual(len(problems), 1, problems)
        self.assertIn('[apps."so.tilo.a"] x86_64: raised from 1000000 to 1000001', problems[0])

    def test_a_new_raise_file_allows_its_growth(self):
        self.assertEqual(ratchet.check(budget(), budget(dictation=app_raise()), COLLECTION), [])

    def test_a_raise_file_from_before_allows_nothing_new(self):
        before = budget(dictation=app_raise())
        after = budget(TEXT.replace("x86_64 = 1000000", "x86_64 = 1065536"), dictation=app_raise())
        self.assertEqual(len(ratchet.check(before, after, COLLECTION)), 1)

    def test_a_lower_budget_passes(self):
        after = budget(TEXT.replace("x86_64 = 3000000", "x86_64 = 2097152"))
        self.assertEqual(ratchet.check(budget(), after, COLLECTION), [])

    def test_a_raise_file_needs_a_reason_and_a_run(self):
        problems = ratchet.check(budget(), budget(lazy=app_raise(reason='reason = "bigger"\n')), COLLECTION)
        self.assertTrue(any("needs a reason" in problem for problem in problems), problems)

    def test_a_raise_file_may_name_the_t_run_that_measured_it(self):
        measured = 'reason = "the toolkit gained guarded dictation"\nrun = "r5260902b38"\n'
        self.assertEqual(ratchet.check(budget(), budget(lazy=app_raise(reason=measured)), COLLECTION), [])
        unmeasured = 'reason = "the toolkit gained guarded dictation"\nrun = "yesterday"\n'
        problems = ratchet.check(budget(), budget(lazy=app_raise(reason=unmeasured)), COLLECTION)
        self.assertTrue(any("needs a reason" in problem for problem in problems), problems)

    def test_a_raise_file_may_not_name_an_app_without_a_budget(self):
        problems = ratchet.check(budget(), budget(stray=app_raise(app="so.tilo.c")), COLLECTION)
        self.assertTrue(any("names nothing with a budget" in problem for problem in problems), problems)

    def test_a_raise_may_not_more_than_double_a_budget(self):
        problems = ratchet.check(budget(), budget(huge=app_raise(added=1_000_001)), COLLECTION)
        self.assertTrue(any("more than doubles" in problem for problem in problems), problems)

    def ported(self, x86_64: int, budgeted: int, engine: str = "libtilo_a_engine.so") -> tuple:
        """`so.tilo.a` ported with its x86_64 tapp measured at `x86_64` bytes and budgeted at
        `budgeted`, replacing the Rust engine library `engine`."""
        port = f'{REASON}[ported."so.tilo.a"]\nx86_64 = {x86_64}\nengine = "{engine}"\n'
        return budget(), budget(TEXT.replace("x86_64 = 1000000", f"x86_64 = {budgeted}"), port=port)

    def test_a_ported_package_starts_again_from_its_measured_size_plus_headroom(self):
        before, after = self.ported(2_500_000, ratchet.budget_for(2_500_000, 0.01))
        self.assertEqual(ratchet.check(before, after, COLLECTION, {"so.tilo.a"}, set()), [])

    def test_a_ported_package_gets_no_more_than_its_measured_size_plus_headroom(self):
        before, after = self.ported(2_500_000, 6_000_000)
        self.assertEqual(ratchet.check(before, after, COLLECTION, {"so.tilo.a"}, set()),
                         ['[apps."so.tilo.a"] x86_64: a ported package\'s first budget is its measured '
                          "2500000 bytes plus headroom, 2555904 bytes, not 6000000"])

    def test_only_a_tilolang_package_is_ported(self):
        before, after = self.ported(2_500_000, ratchet.budget_for(2_500_000, 0.01))
        self.assertEqual(ratchet.check(before, after, COLLECTION, {"so.tilo.b"}, set()),
                         ['raise port.toml: [ported."so.tilo.a"] is not a tilolang package'])

    def test_a_ported_package_takes_its_engine_librarys_runtime_budget_with_it(self):
        before, after = self.ported(2_500_000, ratchet.budget_for(2_500_000, 0.01))
        problems = ratchet.check(before, after, COLLECTION, {"so.tilo.a"}, {"libtilo_a_engine.so"})
        self.assertEqual(len(problems), 1, problems)
        self.assertIn("replaces libtilo_a_engine.so, which still has a runtime budget", problems[0])

    def test_a_raise_file_from_before_ports_nothing_new(self):
        port = f'{REASON}[ported."so.tilo.a"]\nx86_64 = 2500000\n'
        before = budget(port=port)
        after = budget(TEXT.replace("x86_64 = 1000000", "x86_64 = 2555904"), port=port)
        self.assertEqual(len(ratchet.check(before, after, COLLECTION, {"so.tilo.a"}, set())), 1)

    def test_a_raised_fleet_ceiling_needs_a_raise_file(self):
        interim = HEADER + "\n[fleet.interim.x86_64]\np90 = 4500000\n" + APPS
        problems = ratchet.check(budget(), budget(interim), COLLECTION)
        self.assertIn("fleet x86_64 p90: raised from 4000000 to 4500000 beyond the 0 bytes its new raise files add",
                      problems)
        fleet_raise = REASON + "[fleet.x86_64]\np90 = 500000\n"
        raised = budget(settings=fleet_raise)
        self.assertEqual(raised.fleet_ceilings()[("x86_64", "p90")], 4_500_000)
        self.assertEqual(ratchet.check(budget(), raised, COLLECTION), [])

    def test_a_kpi_target_and_the_headroom_only_decrease(self):
        after = budget(TEXT.replace("p50 = 2000000", "p50 = 2100000").replace("headroom = 0.01", "headroom = 0.05"))
        problems = ratchet.check(budget(), after, COLLECTION)
        self.assertIn("headroom raised", problems)
        self.assertTrue(any("KPI target p50 raised" in problem for problem in problems), problems)

    def test_a_new_app_starts_at_most_at_the_max_target(self):
        new = TEXT + '\n[apps."so.tilo.c"]\nx86_64 = 6000000\naarch64 = 6000001\n'
        problems = ratchet.check(budget(), budget(new), COLLECTION | {"so.tilo.c"})
        self.assertEqual(problems, ['[apps."so.tilo.c"] aarch64: a new app starts at most at the KPI max target, '
                                    "6000000 bytes"])

    def test_the_budgeted_apps_are_the_default_collection(self):
        problems = ratchet.check(None, budget(), {"so.tilo.a", "so.tilo.c"})
        self.assertIn('so.tilo.c is in the default collection without a budget; add [apps."so.tilo.c"] '
                      "(a new app may start at the KPI max target, 6000000 bytes, until it is measured)", problems)
        self.assertIn("so.tilo.b has a budget but is not in the default collection; remove it", problems)

    def test_every_app_has_a_budget_per_architecture(self):
        problems = ratchet.check(None, budget(TEXT.replace("aarch64 = 900000\n", "")), COLLECTION)
        self.assertEqual(problems, ['[apps."so.tilo.a"] needs a positive byte budget for each of x86_64, aarch64'])

    def test_an_interim_ceiling_at_or_below_its_target_is_removed(self):
        text = HEADER + "\n[fleet.interim.aarch64]\np50 = 2000000\n" + APPS
        self.assertEqual(ratchet.check(None, budget(text), COLLECTION),
                         ["[fleet.interim.aarch64] p50 is not above the KPI target; remove it"])


class Revisions(unittest.TestCase):
    def repository(self) -> pathlib.Path:
        root = pathlib.Path(tempfile.mkdtemp())
        self.addCleanup(lambda: subprocess.run(["rm", "-rf", str(root)], check=False))

        def git(*args: str) -> None:
            subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@invalid", *args],
                           cwd=root, check=True, capture_output=True)

        git("init", "-q")
        (root / "README").write_text("before the budget\n")
        git("add", "README")
        git("commit", "-q", "-m", "first")
        directory = root / ratchet.DIRECTORY
        (directory / "raises").mkdir(parents=True)
        (directory / "budget.toml").write_text(TEXT)
        (directory / "raises" / "dictation.toml").write_text(app_raise())
        git("add", ".")
        git("commit", "-q", "-m", "second")
        return root

    def test_the_budget_and_its_raises_are_read_at_a_revision(self):
        root = self.repository()
        at = ratchet.load_at("HEAD", root)
        self.assertEqual(at.app_totals()[("so.tilo.a", "x86_64")], 1_065_536)
        self.assertEqual(ratchet.load(root).app_totals(), at.app_totals())

    def test_a_revision_before_the_budget_has_none(self):
        self.assertIsNone(ratchet.load_at("HEAD~1", self.repository()))

    def test_an_unknown_revision_fails_instead_of_passing(self):
        with self.assertRaises(ValueError):
            ratchet.load_at("0" * 40, self.repository())


class CommittedBudget(unittest.TestCase):
    def test_the_committed_budget_is_well_formed_and_names_the_default_collection(self):
        self.assertEqual(ratchet.check(None, ratchet.load(), ratchet.default_collection()), [])

    def test_its_raise_files_are_valid(self):
        current = ratchet.load()
        for name, raised in sorted(current.raises.items()):
            with self.subTest(raise_file=name):
                self.assertEqual(ratchet.raise_problems(name, raised, current), [])


if __name__ == "__main__":
    unittest.main()


class FetchCommit(unittest.TestCase):
    def test_a_git_dir_a_hook_exports_is_never_the_one_made_bare(self):
        """Inside a git hook GIT_DIR names the caller's repository; making the fetch cache must
        not turn that repository bare or fetch into it."""
        import os
        from unittest import mock

        with tempfile.TemporaryDirectory() as scratch:
            scratch = pathlib.Path(scratch)
            caller = scratch / "caller"
            subprocess.run(["git", "init", "-q", str(caller)], check=True)
            source = scratch / "source"
            subprocess.run(["git", "init", "-q", str(source)], check=True)
            subprocess.run(["git", "-C", str(source), "-c", "user.name=t", "-c", "user.email=t@t",
                            "commit", "-q", "--allow-empty", "-m", "c"], check=True)
            commit = subprocess.run(["git", "-C", str(source), "rev-parse", "HEAD"], check=True,
                                    capture_output=True, text=True).stdout.strip()
            source_dir = str(source / ".git")
            subprocess.run(["git", "-C", str(source), "config", "uploadpack.allowAnySHA1InWant", "true"],
                           check=True)
            cache = scratch / "cache"
            with mock.patch.dict(os.environ, {"GIT_DIR": str(caller / ".git")}):
                ratchet.fetch_commit(commit, cache, source_dir)
            bare = subprocess.run(["git", "-C", str(caller), "config", "--get", "core.bare"],
                                  capture_output=True, text=True).stdout.strip()
            self.assertEqual(bare, "false")
            self.assertTrue((cache / "HEAD").is_file())
