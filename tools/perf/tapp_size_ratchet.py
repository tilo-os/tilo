#!/usr/bin/env python3
"""Per-app size budgets for the shipped tapps, and the fleet check over them.

"Apps are ~2 MB" is a marketed claim. The KPI behind it ("App package size")
is the bytes of the signed
`.tapp` a person downloads, per architecture: median <= 2 MB, p90 <= 4 MB and
max <= 6 MB, ratcheted per app. Two checks hold it:

- **Per app, when the tapp is packaged.** `measure DIR` reads what
  dist/apps/package-apps.sh wrote (`index.json` and `tapp/`): the app release
  runs it on the tapps it has just built and signed, which are the affected
  apps only. It fails when an app is over its budget or has none.
- **The fleet, nightly.** `fleet ENTRIES_JSON` reads the public registry's
  `entries` index (t's perf-footprint, footprint group). Each budgeted app's
  newest tapp is held to its budget, and the median, p90 and max of those
  apps are held to the fleet ceilings. The budgets are those of the commit
  the newest release was built from: the registry serves the last release
  until the next one publishes, and a later commit's budgets describe apps
  that are not published yet (its `app-sizes-<arch>` checks measure those).

`check-budget --base REV` runs in diff-based checks without building
anything. It fails when a budget is larger than at REV beyond what the raise
files new in the change add. It also fails when the budgeted apps are not
exactly the default collection, so a new app brings its budget in the same
pull request.

`tools/perf/tapp-size-budget/budget.toml` holds the budgets. Each budget is a
measurement plus `headroom`, rounded up to 64 KiB. `raises/<change>.toml`
adds bytes to apps or fleet ceilings, one file per change, so concurrent
changes never edit the same line. A package that became a tilolang package
gets a first budget again, as a new app does, from a raise file's
`[ported."<app>"]` table: its measured bytes per architecture, and the Rust
engine library it replaces (`engine`), whose runtime budget goes in the same
change. When an app shrinks, `measure` and `fleet`
print the lower budget to commit. docs/measurements/app-package-size.md says how
to raise a budget.

The population is the default collection's apps: what the app release builds
and publishes as apps. The runtime package (`so.tilo.runtime`, its own KPI)
and the runtime and provider stubs are not apps. Packages the registry still
lists without a source in this repository are not counted either. `fleet`
names every package it leaves out.
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import math
import os
import pathlib
import re
import subprocess
import sys
import tempfile
import tomllib
from typing import Any, Iterable

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parents[1]
sys.path.insert(0, str(HERE))

import record  # noqa: E402

DIRECTORY = "tools/perf/tapp-size-budget"
RUNTIME_DIRECTORY = "tools/perf/runtime-size-budget"
STATS = {"p50": 50.0, "p90": 90.0, "max": 100.0}
# A budget this much lower than the current one is worth committing.
SLACK = 0.01
ROUNDING = 64 * 1024
MIN_REASON = 20


def ints(table: Any) -> dict[str, int]:
    if not isinstance(table, dict):
        return {}
    return {key: value for key, value in table.items() if isinstance(value, int)}


class Budget:
    def __init__(self, text: str, raises: dict[str, str] | None = None) -> None:
        self.data = tomllib.loads(text)
        # raise file name -> its parsed TOML
        self.raises = {name: tomllib.loads(body) for name, body in (raises or {}).items()}

    @property
    def headroom(self) -> float:
        return float(self.data.get("headroom", 0))

    @property
    def architectures(self) -> list[str]:
        return [arch for arch in self.data.get("architectures", []) if isinstance(arch, str)]

    @property
    def targets(self) -> dict[str, int]:
        return {stat: value for stat, value in ints(self.data.get("fleet", {})).items() if stat in STATS}

    @property
    def interim(self) -> dict[str, dict[str, int]]:
        table = self.data.get("fleet", {}).get("interim", {})
        return {arch: ints(stats) for arch, stats in table.items()} if isinstance(table, dict) else {}

    def apps(self) -> set[str]:
        return set(self.data.get("apps", {}))

    def added(self, kind: str, names: set[str] | None = None) -> dict[tuple[str, str], int]:
        """Bytes the raise files (or only `names`) add, by (app or arch, arch or stat)."""
        sums: dict[tuple[str, str], int] = {}
        for name, raised in self.raises.items():
            if names is not None and name not in names:
                continue
            table = raised.get(kind, {})
            for outer, inner in (table.items() if isinstance(table, dict) else ()):
                for key, value in ints(inner).items():
                    sums[(outer, key)] = sums.get((outer, key), 0) + value
        return sums

    def app_totals(self) -> dict[tuple[str, str], int]:
        """Each (app, architecture) budget, its raises included."""
        totals = {(app, arch): value for app, table in self.data.get("apps", {}).items()
                  for arch, value in ints(table).items()}
        for key, value in self.added("apps").items():
            if key in totals:
                totals[key] += value
        return totals

    def ported(self, names: set[str] | None = None) -> dict[tuple[str, str], int]:
        """Measured bytes of each ported package the raise files (or only `names`) name, by
        (app, architecture)."""
        measured: dict[tuple[str, str], int] = {}
        for name, raised in self.raises.items():
            if names is not None and name not in names:
                continue
            table = raised.get("ported", {})
            for app, inner in (table.items() if isinstance(table, dict) else ()):
                for arch, value in ints(inner).items():
                    measured[(app, arch)] = value
        return measured

    def fleet_ceilings(self) -> dict[tuple[str, str], int]:
        """Each (architecture, statistic) ceiling: the interim one where set, else the KPI target."""
        targets, interim = self.targets, self.interim
        ceilings = {(arch, stat): interim.get(arch, {}).get(stat, targets[stat])
                    for arch in self.architectures for stat in STATS if stat in targets}
        for key, value in self.added("fleet").items():
            if key in ceilings:
                ceilings[key] += value
        return ceilings


def git(root: pathlib.Path, *args: str) -> subprocess.CompletedProcess:
    """Git in `root` alone. A git hook or `rebase --exec` exports GIT_DIR and friends, and those
    win over the working directory: `init --bare` would then turn the caller's own repository
    bare, and a fetch would land in it. So the git variables never reach these commands."""
    env = {key: value for key, value in os.environ.items() if not key.startswith("GIT_")}
    return subprocess.run(["git", *args], cwd=root, env=env, capture_output=True, text=True, check=False)


def load(root: pathlib.Path = REPO) -> Budget:
    directory = root / DIRECTORY
    raises = {path.name: path.read_text() for path in sorted((directory / "raises").glob("*.toml"))}
    return Budget((directory / "budget.toml").read_text(), raises)


def load_at(revision: str, root: pathlib.Path = REPO) -> Budget | None:
    """The budget at `revision`, or None when the revision has none. An unknown revision fails."""
    if git(root, "rev-parse", "--verify", "--quiet", f"{revision}^{{commit}}").returncode != 0:
        raise ValueError(f"cannot read revision {revision}: fetch it before comparing budgets")
    shown = git(root, "show", f"{revision}:{DIRECTORY}/budget.toml")
    if shown.returncode != 0:
        return None
    raises = {}
    listed = git(root, "ls-tree", "--name-only", revision, f"{DIRECTORY}/raises/")
    for path in listed.stdout.split():
        if path.endswith(".toml"):
            raises[pathlib.PurePosixPath(path).name] = git(root, "show", f"{revision}:{path}").stdout
    return Budget(shown.stdout, raises)


def budgeted_engines(root: pathlib.Path = REPO) -> set[str]:
    """Every engine library the runtime's budget or one of its raise files names."""
    directory = root / RUNTIME_DIRECTORY
    tables = [tomllib.loads((directory / "budget.toml").read_text())]
    tables += [tomllib.loads(path.read_text()) for path in sorted((directory / "raises").glob("*.toml"))]
    return {engine for table in tables for arch in table.get("engines", {}).values()
            if isinstance(arch, dict) for engine in arch}


def tilolang_packages(root: pathlib.Path = REPO) -> set[str]:
    """Package ids of the tilolang packages."""
    module = app_release(root)
    return {app["id"] for app in module.app_catalog(root).values() if module.kind_of(app) == "tilolang"}


def app_release(root: pathlib.Path = REPO) -> Any:
    """tools/apps/app_release.py, which knows the apps and the collections."""
    spec = importlib.util.spec_from_file_location("app_release", root / "tools/apps/app_release.py")
    assert spec and spec.loader
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def default_collection(root: pathlib.Path = REPO) -> set[str]:
    """Package ids of the default collection: what the app release publishes as apps, with
    the tilolang packages they use, which it publishes and measures as apps of their own."""
    module = app_release(root)
    catalog = module.app_catalog(root)
    names = module.resolve_collection("default", catalog, module.config(root / "dist/apps/app-collections.toml"))
    return {catalog[name]["id"] for name in module.with_used_packages(names, catalog)}


def budget_for(size: int, headroom: float) -> int:
    return math.ceil(size * (1 + headroom) / ROUNDING) * ROUNDING


def run_label() -> str:
    number = os.environ.get("GITHUB_RUN_NUMBER", "")
    return number if number.isdigit() else "<the the app release run number>"


def raise_hint(over: dict[str, tuple[int, int]], arch: str) -> str:
    lines = [f"A deliberate growth adds one raise file for the change, {DIRECTORY}/raises/<change>.toml",
             "(the other architecture's job prints its own lines; docs/measurements/app-package-size.md):",
             '    reason = "<why these apps grew, at least 20 characters>"',
             f"    run = {run_label()}"]
    for app, (added, measured) in sorted(over.items()):
        lines += [f'    [apps."{app}"]',
                  f"    {arch} = {added}  # +{measured} measured, rounded up to a {ROUNDING // 1024} KiB step"]
    return "\n".join(lines)


def judge_apps(sizes: dict[str, int], arch: str, budget: Budget,
               verbose: bool = True, failed: list[tuple[str, str]] | None = None,
               *, suggest_raise: bool = True) -> tuple[int, list[str]]:
    """Each app's bytes against its budget on `arch`.

    With `failed`, a list, an app over its budget or without one is appended to it as
    `(app, reason)` and does not fail the run: the release names that app and leaves it on its
    last good release, and the apps beside it still publish."""
    limits = budget.app_totals()
    lines: list[str] = []
    over: dict[str, tuple[int, int]] = {}
    missing = False
    for app, size in sorted(sizes.items()):
        proposed = budget_for(size, budget.headroom)
        limit = limits.get((app, arch))
        if limit is None:
            missing = True
            lines.append(f'error: {app} {arch}: {size} bytes and no budget; add [apps."{app}"] '
                         f"{arch} = {proposed} to {DIRECTORY}/budget.toml")
            if failed is not None:
                failed.append((app, f"{size} bytes and no size budget; add [apps.\"{app}\"] "
                                    f"{arch} = {proposed} to {DIRECTORY}/budget.toml"))
        elif size > limit:
            over[app] = (proposed - limit, size - limit)
            lines.append(f"error: {app} {arch}: {size} bytes is over its budget of {limit} (+{size - limit})")
            if failed is not None:
                failed.append((app, f"{size} bytes is over its size budget of {limit} bytes "
                                    f"(+{size - limit})"))
        elif proposed < limit * (1 - SLACK):
            lines.append(f"{app} {arch}: {size} bytes, under its budget of {limit}; lower it: "
                         f'[apps."{app}"] {arch} = {proposed}, and drop the app from its raise files')
        elif verbose:
            lines.append(f"{app} {arch}: {size} bytes, within its budget of {limit}")
    if over and failed is None and suggest_raise:
        lines.append(raise_hint(over, arch))
    return (1 if failed is None and (over or missing) else 0), lines


def preview(name: str, compiler: str, budget: Budget) -> int:
    """Measure the portable package alone, before building either native OS runtime."""
    app = app_release().tilolang_catalog().get(name)
    if app is None:
        raise ValueError(f"unknown tilolang package {name!r} (use a release name such as tl-migrate)")
    with tempfile.TemporaryDirectory() as directory:
        out = pathlib.Path(directory)
        build = subprocess.run([
            compiler, "build", REPO / app["dir"], "--locked", "--search", REPO / "apps/tl",
            "--out", out, "--identity", out / "identity.json", "--version", app["version"],
            "--tilo-runtime", app["runtime"], "--tilolang-runtime", app["tilolang_runtime"],
        ])
        if build.returncode:
            return 1
        # The compiler also emits packages this app uses, each with its own budget.
        archive = out / (app["id"].split(".")[-1] + ".tapp")
        sizes = {app["id"]: archive.stat().st_size}
    status = 0
    for arch in budget.architectures:
        status |= emit(*judge_apps(sizes, arch, budget, suggest_raise=False), None)
    return status


def measure(directory: pathlib.Path, budget: Budget, arch: str | None = None,
            every: bool = False, failed: list[tuple[str, str]] | None = None) -> tuple[int, list[str]]:
    """The tapps package-apps.sh wrote to `directory`, each against its budget.

    With `every`, the run built every app there is a budget for: a budget no app of the run
    was measured against is one nobody measured, and fails.
    With `failed`, a list, an app that is over its budget or was not built is appended to it
    as `(name, reason)` and does not fail the run: that app is not published, and the others are."""
    index = json.loads((directory / "index.json").read_text(encoding="utf-8"))
    built = index.get("architecture", "")
    if arch is not None and built != arch:
        return 1, [f"error: {directory}/index.json is for {built!r}, not {arch}"]
    if built not in budget.architectures:
        return 1, [f"error: no budgets for architecture {built!r}"]
    apps = index.get("apps", [])
    if not apps:
        return 1, [f"error: {directory}/index.json lists no app, so nothing was measured"]
    names = {app["id"]: app.get("name", app["id"]) for app in apps}
    sizes = {app["id"]: (directory / "tapp" / app["file"]).stat().st_size for app in apps}
    excluded: list[tuple[str, str]] = []
    status, lines = judge_apps(sizes, built, budget, failed=excluded if failed is not None else None)
    if failed is not None:
        failed.extend((names.get(app, app), reason) for app, reason in excluded)
    if every:
        unbuilt = sorted(app for app, on in budget.app_totals() if on == built and app not in sizes)
        if unbuilt:
            if failed is None:
                status = 1
            lines += [f'error: {app} {built}: has a budget but was not built, so nothing measured it; '
                      f'build it or drop [apps."{app}"] {built}' for app in unbuilt]
            if failed is not None:
                failed.extend((names.get(app, app), f"{built}: not built, so nothing measured it")
                              for app in unbuilt)
    return status, lines


def newest_versions(entries: dict[str, Any]) -> dict[tuple[str, str], dict[str, Any]]:
    """The newest tilo-os version per (package, architecture) in a registry index."""
    newest: dict[tuple[str, str], dict[str, Any]] = {}
    for entry in entries.get("entries", []):
        for version in entry.get("versions", []):
            target = version.get("target", {})
            if target.get("platform") != "tilo-os":
                continue
            key = (entry["package_id"], target["architecture"])
            if key not in newest or version["released_at_unix"] > newest[key]["released_at_unix"]:
                newest[key] = version
    return newest


def release_commit(versions: Iterable[dict[str, Any]]) -> str:
    """The commit that built the newest of these published versions (`+g<sha>` in its version).

    A published package is held to the budgets of the commit that built it. Budgets move with
    the source, and the registry only changes when a release publishes: between releases it
    still serves the previous release's packages, which today's budgets do not describe.
    """
    newest = max(versions, key=lambda version: version["released_at_unix"], default=None)
    if newest is None:
        raise ValueError("no published version to read a release commit from")
    match = re.search(r"\+g([0-9a-f]{40})$", str(newest.get("version", "")))
    if match is None:
        raise ValueError(f"published version {newest.get('version')!r} names no source commit (+g<sha>)")
    return match.group(1)


def fetch_commit(commit: str, git_dir: pathlib.Path, remote: str | None) -> None:
    """Make `commit` readable in `git_dir`: fetched from `remote` (trees only, files on demand)."""
    if remote is None or (git_dir.is_dir() and git(
            git_dir, "rev-parse", "--verify", "--quiet", f"{commit}^{{commit}}").returncode == 0):
        return
    if not (git_dir / "HEAD").is_file():
        git_dir.mkdir(parents=True, exist_ok=True)
        for args in (("init", "-q", "--bare"), ("remote", "add", "origin", remote)):
            if (done := git(git_dir, *args)).returncode != 0:
                raise ValueError(f"git {' '.join(args)} in {git_dir}: {done.stderr.strip()}")
    fetched = git(git_dir, "fetch", "-q", "--depth=1", "--filter=blob:none", "--no-tags", "origin", commit)
    if fetched.returncode != 0:
        raise ValueError(f"cannot fetch {commit} from {remote}: {fetched.stderr.strip()}")


def newest_tapps(entries: dict[str, Any]) -> dict[tuple[str, str], int]:
    """Bytes of the newest tilo-os tapp per (package, architecture) in a registry index."""
    sizes = {}
    for key, version in newest_versions(entries).items():
        size = version["tapp_size_bytes"]
        if not isinstance(size, int) or size <= 0:
            raise ValueError(f"invalid tapp_size_bytes {size!r}")
        sizes[key] = size
    if not sizes:
        raise ValueError("the registry index lists no tilo-os tapp")
    return sizes


def judge_stat(arch: str, stat: str, value: int, budget: Budget) -> tuple[int, str]:
    ceiling = budget.fleet_ceilings()[(arch, stat)]
    target = budget.targets[stat]
    interim = budget.interim.get(arch, {}).get(stat)
    head = f"fleet {arch} {stat}: {value} bytes"
    if value > ceiling:
        return 1, (f"error: {head} is over its ceiling of {ceiling} (KPI target {target}); shrink the "
                   f"apps that grew, or a raise file adds [fleet.{arch}] {stat} = "
                   f"{budget_for(value, budget.headroom) - ceiling}")
    if value > target:
        lower = budget_for(value, budget.headroom)
        hint = (f"; lower it: [fleet.interim.{arch}] {stat} = {lower}, without its raise files"
                if lower < ceiling * (1 - SLACK) else "")
        return 0, f"{head}, KPI target {target} not met yet; held to {ceiling}{hint}"
    if interim is not None:
        return 0, f"{head} meets the KPI target {target}; remove [fleet.interim.{arch}] {stat}"
    return 0, f"{head}, within the KPI target {target}"


def fleet(entries: dict[str, Any], budget: Budget) -> tuple[int, list[str]]:
    """The published apps against their budgets, and the fleet against its ceilings."""
    published = newest_tapps(entries)
    population = budget.apps()
    status = 0
    lines = [f"registry sequence {entries.get('sequence', '?')}; {len(population)} budgeted apps"]
    outside = sorted({package for package, _ in published if package not in population})
    if outside:
        lines.append("not apps of the default collection, not counted: " + ", ".join(outside))
    for arch in budget.architectures:
        sizes = {package: size for (package, built), size in published.items()
                 if built == arch and package in population}
        if not sizes:
            status = 1
            lines.append(f"error: {arch}: the registry lists none of the budgeted apps")
            continue
        unpublished = sorted(population - set(sizes))
        if unpublished:
            lines.append(f"{arch}: not published yet, not counted: " + ", ".join(unpublished))
        app_status, app_lines = judge_apps(sizes, arch, budget, verbose=False)
        status |= app_status
        lines += app_lines
        ordered = sorted(float(size) for size in sizes.values())
        lines.append(f"fleet {arch}: {len(ordered)} apps, {int(sum(ordered))} bytes in all")
        for stat, percentile in STATS.items():
            stat_status, line = judge_stat(arch, stat, int(record.nearest_rank(ordered, percentile)), budget)
            status |= stat_status
            lines.append(line)
    return status, lines


def shape_problems(budget: Budget) -> list[str]:
    problems = []
    arches = budget.architectures
    if not arches:
        problems.append("budget.toml names no architectures")
    if set(budget.targets) != set(STATS) or any(value <= 0 for value in budget.targets.values()):
        problems.append(f"[fleet] needs positive {', '.join(STATS)} KPI targets in bytes")
    for app, table in sorted(budget.data.get("apps", {}).items()):
        values = ints(table)
        if set(table) != set(arches) or len(values) != len(table) or any(v <= 0 for v in values.values()):
            problems.append(f'[apps."{app}"] needs a positive byte budget for each of {", ".join(arches)}')
    for arch, stats in sorted(budget.data.get("fleet", {}).get("interim", {}).items()):
        if arch not in arches or not set(stats) <= set(STATS) or len(ints(stats)) != len(stats):
            problems.append(f"[fleet.interim.{arch}] names an unknown architecture or statistic")
        for stat, value in ints(stats).items():
            if stat in budget.targets and value <= budget.targets[stat]:
                problems.append(f"[fleet.interim.{arch}] {stat} is not above the KPI target; remove it")
    return problems


def raise_problems(name: str, raised: dict[str, Any], budget: Budget) -> list[str]:
    problems = []
    reason, run = raised.get("reason"), raised.get("run")
    # The run that measured the growth: a the app release run number, or the t run
    # (`r` and its hex id, as `t test` prints it) of an app-sizes check.
    measured = ((isinstance(run, int) and not isinstance(run, bool) and run > 0)
                or (isinstance(run, str) and re.fullmatch(r"r[0-9a-f]{6,}", run) is not None))
    if not (isinstance(reason, str) and len(reason.strip()) >= MIN_REASON and measured):
        problems.append(f"raise {name} needs a reason of at least {MIN_REASON} characters "
                        "and the run that measured the growth")
    unknown = set(raised) - {"reason", "run", "apps", "fleet", "ported"}
    if unknown:
        problems.append(f"raise {name} has unknown keys {sorted(unknown)}")
    totals, targets = budget.app_totals(), budget.targets
    adds = 0
    for kind, valid in (("apps", lambda outer, key: (outer, key) in totals),
                        ("fleet", lambda outer, key: outer in budget.architectures and key in STATS)):
        table = raised.get(kind, {})
        for outer, inner in (table.items() if isinstance(table, dict) else ()):
            for key, value in (inner.items() if isinstance(inner, dict) else ()):
                adds += 1
                if not valid(outer, key):
                    problems.append(f"raise {name}: [{kind}.\"{outer}\"] {key} names nothing with a budget")
                elif not isinstance(value, int) or value <= 0:
                    problems.append(f"raise {name}: [{kind}.\"{outer}\"] {key} must add a positive byte count")
                else:
                    base = (budget.data["apps"][outer][key] if kind == "apps" else targets.get(key, 0))
                    if value > base:
                        problems.append(f"raise {name}: [{kind}.\"{outer}\"] {key} more than doubles its budget")
    ported = raised.get("ported", {})
    for app, inner in (ported.items() if isinstance(ported, dict) else ()):
        adds += 1
        measured = ints(inner)
        if not isinstance(inner, dict) or not measured or any(value <= 0 for value in measured.values()):
            problems.append(f'raise {name}: [ported."{app}"] needs its measured bytes for an architecture')
        elif any((app, arch) not in totals for arch in measured):
            problems.append(f'raise {name}: [ported."{app}"] names nothing with a budget')
        engine = inner.get("engine") if isinstance(inner, dict) else None
        if engine is not None and not isinstance(engine, str):
            problems.append(f'raise {name}: [ported."{app}"] engine names the library it replaces')
        if isinstance(inner, dict) and set(inner) - set(measured) - {"engine"}:
            problems.append(f'raise {name}: [ported."{app}"] has unknown keys '
                            f"{sorted(set(inner) - set(measured) - {'engine'})}")
    if adds == 0:
        problems.append(f"raise {name} adds nothing")
    return problems


def ported_problems(budget: Budget, new_raises: set[str], tilolang: set[str] | None,
                    engines: set[str] | None) -> list[str]:
    """A package ported in this change is a tilolang package now, and the engine library it
    replaces has no runtime budget left beside its new one."""
    problems = []
    for name in sorted(new_raises):
        ported = budget.raises[name].get("ported", {})
        for app, inner in (ported.items() if isinstance(ported, dict) else ()):
            if tilolang is not None and app not in tilolang:
                problems.append(f'raise {name}: [ported."{app}"] is not a tilolang package')
            engine = inner.get("engine") if isinstance(inner, dict) else None
            if isinstance(engine, str) and engines is not None and engine in engines:
                problems.append(f'raise {name}: [ported."{app}"] replaces {engine}, which still has a '
                                f"runtime budget; remove it from {RUNTIME_DIRECTORY} in the same change")
    return problems


def increases(before: Budget, after: Budget, new_raises: set[str]) -> list[str]:
    problems = []
    if after.headroom > before.headroom:
        problems.append("headroom raised")
    for stat, value in after.targets.items():
        if value > before.targets.get(stat, value):
            problems.append(f"KPI target {stat} raised; the KPI sets it")
    for kind, old, new in (("apps", before.app_totals(), after.app_totals()),
                           ("fleet", before.fleet_ceilings(), after.fleet_ceilings())):
        allowance = after.added(kind, new_raises)
        ported = after.ported(new_raises) if kind == "apps" else {}
        for key, total in sorted(new.items()):
            label = f'[apps."{key[0]}"] {key[1]}' if kind == "apps" else f"fleet {key[0]} {key[1]}"
            if key in ported:
                # A ported package starts again from what it measures, as a new app does.
                first = budget_for(ported[key], after.headroom)
                if total != first:
                    problems.append(f"{label}: a ported package's first budget is its measured "
                                    f"{ported[key]} bytes plus headroom, {first} bytes, not {total}")
            elif key in old:
                if total - old[key] > allowance.get(key, 0):
                    problems.append(f"{label}: raised from {old[key]} to {total} beyond the "
                                    f"{allowance.get(key, 0)} bytes its new raise files add")
            elif kind == "apps" and total > after.targets.get("max", 0):
                problems.append(f"{label}: a new app starts at most at the KPI max target, "
                                f"{after.targets.get('max', 0)} bytes")
    return problems


def check(before: Budget | None, after: Budget, collection: set[str] | None,
          tilolang: set[str] | None = None, engines: set[str] | None = None) -> list[str]:
    problems = shape_problems(after)
    new_raises = set(after.raises) - set(before.raises if before is not None else {})
    for name in sorted(new_raises):
        problems += raise_problems(name, after.raises[name], after)
    problems += ported_problems(after, new_raises, tilolang, engines)
    if collection is not None:
        apps = after.apps()
        for app in sorted(collection - apps):
            problems.append(f'{app} is in the default collection without a budget; add [apps."{app}"] '
                            f"(a new app may start at the KPI max target, "
                            f"{after.targets.get('max', 0)} bytes, until it is measured)")
        for app in sorted(apps - collection):
            problems.append(f"{app} has a budget but is not in the default collection; remove it")
    if before is not None:
        problems += increases(before, after, new_raises)
    return problems


def seed(entries: dict[str, Any], budget: Budget, collection: set[str]) -> list[str]:
    """[apps] tables for the default collection from a registry index, today's sizes plus headroom."""
    published = newest_tapps(entries)
    lines = [f"# Seeded from registry sequence {entries.get('sequence', '?')}."]
    for app in sorted(collection):
        lines += ["", f'[apps."{app}"]']
        for arch in budget.architectures:
            size = published.get((app, arch))
            value = budget_for(size, budget.headroom) if size else budget.targets.get("max", 0)
            note = "" if size else "  # not published yet: the KPI max target"
            lines.append(f"{arch} = {value}{note}")
    return lines


def emit(status: int, lines: list[str], summary: pathlib.Path | None) -> int:
    for line in lines:
        print(line, file=sys.stderr if line.startswith("error:") else sys.stdout)
    if summary is not None:
        with summary.open("a", encoding="utf-8") as handle:
            handle.write("```\n" + "\n".join(lines) + "\n```\n")
    return status


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    commands = parser.add_subparsers(dest="command", required=True)
    quick = commands.add_parser("preview", help="build one portable tilolang package and check each budget")
    quick.add_argument("app")
    quick.add_argument("--compiler", default="tilolang")
    measured = commands.add_parser("measure", help="tapps package-apps.sh wrote, against their budgets")
    measured.add_argument("directory", type=pathlib.Path)
    measured.add_argument("--arch")
    measured.add_argument("--summary", type=pathlib.Path)
    measured.add_argument("--every", action="store_true",
                          help="the run built every app with a budget; a budget nothing measured fails")
    measured.add_argument("--per-app-failures", type=pathlib.Path,
                          help="write each app over its budget, or not built, to this file as "
                               "`name<TAB>reason` instead of failing the run")
    fleet_parser = commands.add_parser("fleet", help="the registry index against the budgets and fleet ceilings")
    fleet_parser.add_argument("entries", type=pathlib.Path)
    fleet_parser.add_argument("--summary", type=pathlib.Path)
    fleet_parser.add_argument("--git-dir", type=pathlib.Path, default=REPO,
                              help="where to read the release commit's budgets (default: this checkout)")
    fleet_parser.add_argument("--fetch-from", help="fetch the release commit from this repository when missing")
    checked = commands.add_parser("check-budget", help="budgets only decrease without a raise file")
    checked.add_argument("--base", required=True)
    seeded = commands.add_parser("seed", help="print [apps] tables from a registry index")
    seeded.add_argument("entries", type=pathlib.Path)
    args = parser.parse_args(argv)
    try:
        current = load()
        if args.command == "preview":
            return preview(args.app, args.compiler, current)
        if args.command == "measure":
            if args.per_app_failures is None:
                return emit(*measure(args.directory, current, args.arch, args.every), args.summary)
            failed: list[tuple[str, str]] = []
            status, lines = measure(args.directory, current, args.arch, args.every, failed)
            args.per_app_failures.write_text(
                "".join(f"{name}\t{reason}\n" for name, reason in failed), encoding="utf-8")
            return emit(status, lines, args.summary)
        if args.command == "fleet":
            entries = json.loads(args.entries.read_text(encoding="utf-8"))
            apps = current.apps()
            commit = release_commit(version for (package, _), version in newest_versions(entries).items()
                                    if package in apps)
            fetch_commit(commit, args.git_dir, args.fetch_from)
            released = load_at(commit, args.git_dir)
            if released is None:
                raise ValueError(f"{commit} has no {DIRECTORY}/budget.toml")
            status, lines = fleet(entries, released)
            lines.insert(1, f"held to the budgets of {commit}, which built the newest release")
            return emit(status, lines, args.summary)
        if args.command == "seed":
            entries = json.loads(args.entries.read_text(encoding="utf-8"))
            return emit(0, seed(entries, current, default_collection()), None)
        problems = check(load_at(args.base), current, default_collection(), tilolang_packages(),
                         budgeted_engines())
    except (ValueError, KeyError, OSError, tomllib.TOMLDecodeError) as error:
        print(f"tapp_size_ratchet.py: {error}", file=sys.stderr)
        return 1
    for problem in problems:
        print(f"error: {problem}", file=sys.stderr)
    if not problems:
        print(f"{len(current.apps())} app budgets checked against {args.base}")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
